use super::push_unique;

#[derive(Clone)]
enum Kind {
    Leaf(Vec<u8>),
    Container {
        prefix: Vec<u8>,
        children: Vec<Node>,
    },
}

#[derive(Clone)]
struct Node {
    typ: [u8; 4],
    kind: Kind,
    old_payload_start: usize,
    old_end: usize,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn box_header(data: &[u8], pos: usize, end: usize) -> Result<([u8; 4], usize, usize), String> {
    if pos + 8 > end {
        return Err("Truncated ISO-BMFF box header".into());
    }
    let size32 = be32(&data[pos..pos + 4]);
    let mut typ = [0u8; 4];
    typ.copy_from_slice(&data[pos + 4..pos + 8]);
    let (header_len, size) = if size32 == 1 {
        if pos + 16 > end {
            return Err("Truncated ISO-BMFF large size".into());
        }
        let size64 = be64(&data[pos + 8..pos + 16]);
        if size64 < 16 || size64 > (end - pos) as u64 {
            return Err("Invalid ISO-BMFF box size".into());
        }
        (16usize, size64 as usize)
    } else if size32 == 0 {
        (8usize, end - pos)
    } else {
        let size = size32 as usize;
        if size < 8 || pos + size > end {
            return Err("Invalid ISO-BMFF box size".into());
        }
        (8usize, size)
    };
    Ok((typ, header_len, size))
}

fn is_container(typ: &[u8; 4]) -> bool {
    matches!(
        typ,
        b"moov"
            | b"trak"
            | b"mdia"
            | b"minf"
            | b"stbl"
            | b"edts"
            | b"dinf"
            | b"mvex"
            | b"moof"
            | b"traf"
    )
}

fn parse_node(data: &[u8], start: usize, end: usize, depth: usize) -> Result<Node, String> {
    let (typ, header_len, size) = box_header(data, start, end)?;
    let payload_start = start + header_len;
    let box_end = start + size;
    if is_container(&typ) && depth < 16 {
        let mut children = Vec::new();
        let mut p = payload_start;
        while p < box_end {
            let (_, _, child_size) = box_header(data, p, box_end)?;
            children.push(parse_node(data, p, p + child_size, depth + 1)?);
            p += child_size;
        }
        return Ok(Node {
            typ,
            kind: Kind::Container {
                prefix: Vec::new(),
                children,
            },
            old_payload_start: payload_start,
            old_end: box_end,
        });
    }
    Ok(Node {
        typ,
        kind: Kind::Leaf(data[payload_start..box_end].to_vec()),
        old_payload_start: payload_start,
        old_end: box_end,
    })
}

fn parse_top(data: &[u8]) -> Result<Vec<Node>, String> {
    let mut nodes = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let (typ, _, size) = box_header(data, pos, data.len())?;
        let node = if &typ == b"moov" {
            parse_node(data, pos, pos + size, 0)?
        } else {
            let (_, header_len, _) = box_header(data, pos, data.len())?;
            let box_end = pos + size;
            Node {
                typ,
                kind: Kind::Leaf(data[pos + header_len..box_end].to_vec()),
                old_payload_start: pos + header_len,
                old_end: box_end,
            }
        };
        nodes.push(node);
        pos += size;
    }
    Ok(nodes)
}

fn find_handler_type(node: &Node) -> Option<[u8; 4]> {
    if let Kind::Leaf(payload) = &node.kind {
        if &node.typ == b"hdlr" && payload.len() >= 12 {
            let mut t = [0u8; 4];
            t.copy_from_slice(&payload[8..12]);
            return Some(t);
        }
    }
    None
}

fn trak_is_metadata_track(node: &Node) -> bool {
    if let Kind::Container { children, .. } = &node.kind {
        for child in children {
            if &child.typ == b"mdia" {
                if let Kind::Container {
                    children: mdia_children,
                    ..
                } = &child.kind
                {
                    for md in mdia_children {
                        if let Some(h) = find_handler_type(md) {
                            if &h == b"meta" || &h == b"tmcd" {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

fn zero_timestamps(node: &mut Node) -> bool {
    if let Kind::Leaf(payload) = &mut node.kind {
        if matches!(&node.typ, b"mvhd" | b"tkhd" | b"mdhd") && payload.len() >= 8 {
            let version = payload[0];
            let (c0, c1) = if version == 1 {
                if payload.len() < 20 {
                    return false;
                }
                (4usize, 12usize)
            } else {
                if payload.len() < 12 {
                    return false;
                }
                (4usize, 8usize)
            };
            let width = if version == 1 { 8 } else { 4 };
            let mut changed = false;
            if payload[c0..c0 + width].iter().any(|&b| b != 0) {
                payload[c0..c0 + width].fill(0);
                changed = true;
            }
            if payload[c1..c1 + width].iter().any(|&b| b != 0) {
                payload[c1..c1 + width].fill(0);
                changed = true;
            }
            return changed;
        }
    }
    false
}

fn clean_children(children: &mut Vec<Node>, removed: &mut Vec<String>) -> bool {
    let mut changed = false;
    let mut kept = Vec::with_capacity(children.len());
    for mut child in children.drain(..) {
        if &child.typ == b"udta" {
            push_unique(removed, "User data");
            changed = true;
            continue;
        }
        if &child.typ == b"meta" {
            push_unique(removed, "Metadata container");
            changed = true;
            continue;
        }
        if &child.typ == b"uuid" {
            push_unique(removed, "XMP / UUID metadata");
            changed = true;
            continue;
        }
        if &child.typ == b"trak" && trak_is_metadata_track(&child) {
            push_unique(removed, "Metadata track");
            changed = true;
            continue;
        }
        if zero_timestamps(&mut child) {
            push_unique(removed, "Timestamps");
        }
        if let Kind::Container {
            children: ref mut sub,
            ..
        } = child.kind
        {
            if clean_children(sub, removed) {
                changed = true;
            }
        }
        kept.push(child);
    }
    *children = kept;
    changed
}

fn content_len(node: &Node) -> usize {
    match &node.kind {
        Kind::Leaf(p) => p.len(),
        Kind::Container { prefix, children } => {
            prefix.len() + children.iter().map(serialized_size).sum::<usize>()
        }
    }
}

fn header_len_for(content: usize) -> usize {
    if 8usize
        .checked_add(content)
        .map(|t| t <= u32::MAX as usize)
        .unwrap_or(false)
    {
        8
    } else {
        16
    }
}

fn serialized_size(node: &Node) -> usize {
    let content = content_len(node);
    header_len_for(content) + content
}

fn serialize_node(node: &Node, out: &mut Vec<u8>) {
    let content = content_len(node);
    let hlen = header_len_for(content);
    let total = hlen + content;
    if hlen == 8 {
        out.extend_from_slice(&(total as u32).to_be_bytes());
        out.extend_from_slice(&node.typ);
    } else {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&node.typ);
        out.extend_from_slice(&(total as u64).to_be_bytes());
    }
    match &node.kind {
        Kind::Leaf(p) => out.extend_from_slice(p),
        Kind::Container { prefix, children } => {
            out.extend_from_slice(prefix);
            for child in children {
                serialize_node(child, out);
            }
        }
    }
}

struct MdatMap {
    old_start: usize,
    old_end: usize,
    new_start: usize,
}

fn map_offset(val: u64, maps: &[MdatMap]) -> Result<u64, String> {
    let v = val as usize;
    for m in maps {
        if v >= m.old_start && v < m.old_end {
            let rel = v - m.old_start;
            return Ok((m.new_start + rel) as u64);
        }
    }
    Ok(val)
}

fn patch_chunk_offsets(node: &mut Node, maps: &[MdatMap]) -> Result<(), String> {
    if let Kind::Leaf(payload) = &mut node.kind {
        if &node.typ == b"stco" {
            if payload.len() < 8 {
                return Err("Invalid stco box".into());
            }
            let count = be32(&payload[4..8]) as usize;
            if payload.len() < 8 + count * 4 {
                return Err("Truncated stco box".into());
            }
            for i in 0..count {
                let off = 8 + i * 4;
                let old = be32(&payload[off..off + 4]) as u64;
                let new = map_offset(old, maps)?;
                if new > u32::MAX as u64 {
                    return Err("Chunk offset overflow".into());
                }
                payload[off..off + 4].copy_from_slice(&(new as u32).to_be_bytes());
            }
        } else if &node.typ == b"co64" {
            if payload.len() < 8 {
                return Err("Invalid co64 box".into());
            }
            let count = be32(&payload[4..8]) as usize;
            if payload.len() < 8 + count * 8 {
                return Err("Truncated co64 box".into());
            }
            for i in 0..count {
                let off = 8 + i * 8;
                let old = be64(&payload[off..off + 8]);
                let new = map_offset(old, maps)?;
                payload[off..off + 8].copy_from_slice(&new.to_be_bytes());
            }
        }
        return Ok(());
    }
    if let Kind::Container { children, .. } = &mut node.kind {
        for child in children.iter_mut() {
            patch_chunk_offsets(child, maps)?;
        }
    }
    Ok(())
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    if data.len() < 12 {
        return Err("Invalid ISO-BMFF file".into());
    }
    let mut nodes = parse_top(data)?;
    let mut removed = Vec::new();
    let mut kept = Vec::with_capacity(nodes.len());
    for mut node in nodes.drain(..) {
        if matches!(&node.typ, b"udta" | b"meta" | b"uuid") {
            let label = if &node.typ == b"udta" {
                "User data"
            } else if &node.typ == b"meta" {
                "Metadata container"
            } else {
                "XMP / UUID metadata"
            };
            push_unique(&mut removed, label);
            continue;
        }
        if &node.typ == b"moov" {
            if let Kind::Container { children, .. } = &mut node.kind {
                clean_children(children, &mut removed);
            }
        }
        kept.push(node);
    }

    let mut maps = Vec::new();
    let mut pos = 0usize;
    for node in &kept {
        let total = serialized_size(node);
        if let Kind::Leaf(payload) = &node.kind {
            if &node.typ == b"mdat" {
                let hlen = header_len_for(payload.len());
                maps.push(MdatMap {
                    old_start: node.old_payload_start,
                    old_end: node.old_end,
                    new_start: pos + hlen,
                });
            }
        }
        pos += total;
    }

    for node in &mut kept {
        if &node.typ == b"moov" {
            patch_chunk_offsets(node, &maps)?;
        }
    }

    let total_out: usize = kept.iter().map(serialized_size).sum();
    let mut out = Vec::with_capacity(total_out);
    for node in &kept {
        serialize_node(node, &mut out);
    }
    Ok((out, removed))
}

#[cfg(test)]
fn bx(typ: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(&payload);
    out
}

#[cfg(test)]
fn fullbox0(version: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![version, 0, 0, 0];
    v.extend_from_slice(body);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_sample(stco_offset: u32) -> (Vec<u8>, Vec<u8>, usize) {
        let payload: Vec<u8> = (0..96u16).map(|i| (i * 3 % 251) as u8).collect();
        let mvhd = bx(
            b"mvhd",
            fullbox0(0, &{
                let mut b = Vec::new();
                b.extend_from_slice(&11u32.to_be_bytes());
                b.extend_from_slice(&22u32.to_be_bytes());
                b.extend_from_slice(&1000u32.to_be_bytes());
                b.extend_from_slice(&0u32.to_be_bytes());
                b.extend_from_slice(&[0u8; 80]);
                b
            }),
        );
        let tkhd = bx(
            b"tkhd",
            fullbox0(0, &{
                let mut b = Vec::new();
                b.extend_from_slice(&33u32.to_be_bytes());
                b.extend_from_slice(&44u32.to_be_bytes());
                b.extend_from_slice(&[0u8; 60]);
                b
            }),
        );
        let mdhd = bx(
            b"mdhd",
            fullbox0(0, &{
                let mut b = Vec::new();
                b.extend_from_slice(&55u32.to_be_bytes());
                b.extend_from_slice(&66u32.to_be_bytes());
                b.extend_from_slice(&[0u8; 16]);
                b
            }),
        );
        let mut hdlr_body = Vec::new();
        hdlr_body.extend_from_slice(&0u32.to_be_bytes());
        hdlr_body.extend_from_slice(b"vide");
        hdlr_body.extend_from_slice(&[0u8; 12]);
        let hdlr = bx(b"hdlr", fullbox0(0, &hdlr_body));
        let stco = bx(
            b"stco",
            fullbox0(0, &{
                let mut b = Vec::new();
                b.extend_from_slice(&1u32.to_be_bytes());
                b.extend_from_slice(&stco_offset.to_be_bytes());
                b
            }),
        );
        let stbl = bx(b"stbl", stco);
        let minf = bx(b"minf", stbl);
        let mdia = bx(b"mdia", [mdhd, hdlr, minf].concat());
        let trak = bx(b"trak", [tkhd, mdia].concat());
        let secret = bx(
            &[0xA9, b'n', b'a', b'm'],
            [fullbox0(0, &0u32.to_be_bytes()), b"Secret Title".to_vec()].concat(),
        );
        let udta = bx(b"udta", secret);
        let ilst = bx(
            b"ilst",
            bx(&[0xA9, b'a', b'r', b't'], b"Secret Artist".to_vec()),
        );
        let meta = bx(b"meta", [fullbox0(0, &[]), ilst].concat());
        let moov = bx(b"moov", [mvhd, trak, udta, meta].concat());
        let ftyp = bx(b"ftyp", b"isom\0\0\0\0isommp42".to_vec());
        let mdat = bx(b"mdat", payload.clone());
        let file = [ftyp.clone(), moov.clone(), mdat.clone()].concat();
        let payload_pos = ftyp.len() + moov.len() + 8;
        (file, payload, payload_pos)
    }

    #[test]
    fn strips_userdata_meta_and_timestamps_and_fixes_offsets() {
        let (probe, _, _) = build_sample(0);
        let moov_len_probe = probe.len() - 96;
        let _ = moov_len_probe;
        let ftyp_len = 24usize;
        let placeholder = build_sample(0).0;
        let mdat_size = 8 + 96;
        let moov_len = placeholder.len() - 24 - mdat_size;
        let old_offset = (ftyp_len + moov_len + 8) as u32;
        let (sample, payload, old_payload_pos) = build_sample(old_offset);
        assert_eq!(old_payload_pos, old_offset as usize);

        let (clean, removed) = strip(&sample).unwrap();
        assert!(removed.iter().any(|x| x == "User data"));
        assert!(removed.iter().any(|x| x == "Metadata container"));
        assert!(removed.iter().any(|x| x == "Timestamps"));
        assert!(!clean.windows(4).any(|w| w == b"udta"));
        assert!(!clean.windows(4).any(|w| w == b"ilst"));
        assert!(!clean.windows(12).any(|w| w == b"Secret Title"));
        assert!(!clean.windows(13).any(|w| w == b"Secret Artist"));
        assert!(clean.len() < sample.len());

        let mvhd_pos = clean.windows(4).position(|w| w == b"mvhd").unwrap() + 4;
        assert_eq!(&clean[mvhd_pos + 4..mvhd_pos + 12], &[0u8; 8]);
        let tkhd_pos = clean.windows(4).position(|w| w == b"tkhd").unwrap() + 4;
        assert_eq!(&clean[tkhd_pos + 4..tkhd_pos + 12], &[0u8; 8]);
        let mdhd_pos = clean.windows(4).position(|w| w == b"mdhd").unwrap() + 4;
        assert_eq!(&clean[mdhd_pos + 4..mdhd_pos + 12], &[0u8; 8]);

        let stco_pos = clean.windows(4).position(|w| w == b"stco").unwrap() + 4;
        let new_offset = be32(&clean[stco_pos + 8..stco_pos + 12]) as usize;
        assert_eq!(
            new_offset,
            clean.windows(4).position(|w| w == b"mdat").unwrap() + 4
        );
        assert_eq!(
            &clean[new_offset..new_offset + payload.len()],
            payload.as_slice()
        );
    }
}
