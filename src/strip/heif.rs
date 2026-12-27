use super::push_unique;
use std::collections::{HashMap, HashSet};

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn read_n(data: &[u8], pos: &mut usize, n: usize) -> Result<u64, String> {
    if n > 8 || *pos + n > data.len() {
        return Err("Truncated iloc field".into());
    }
    let mut v = 0u64;
    for i in 0..n {
        v = (v << 8) | data[*pos + i] as u64;
    }
    *pos += n;
    Ok(v)
}

fn write_n(out: &mut Vec<u8>, value: u64, n: usize) {
    for i in (0..n).rev() {
        out.push(((value >> (i * 8)) & 0xFF) as u8);
    }
}

#[derive(Clone)]
struct RawBox {
    typ: [u8; 4],
    start: usize,
    payload_start: usize,
    end: usize,
}

fn raw_boxes(data: &[u8], start: usize, end: usize) -> Result<Vec<RawBox>, String> {
    let mut boxes = Vec::new();
    let mut p = start;
    while p < end {
        if p + 8 > end {
            return Err("Truncated ISO-BMFF box".into());
        }
        let size32 = be32(&data[p..p + 4]);
        let mut typ = [0u8; 4];
        typ.copy_from_slice(&data[p + 4..p + 8]);
        let (hlen, size) = if size32 == 1 {
            if p + 16 > end {
                return Err("Truncated large box".into());
            }
            let s = be64(&data[p + 8..p + 16]);
            if s < 16 || s > (end - p) as u64 {
                return Err("Invalid large box size".into());
            }
            (16usize, s as usize)
        } else if size32 == 0 {
            (8usize, end - p)
        } else {
            let s = size32 as usize;
            if s < 8 || p + s > end {
                return Err("Invalid box size".into());
            }
            (8usize, s)
        };
        boxes.push(RawBox {
            typ,
            start: p,
            payload_start: p + hlen,
            end: p + size,
        });
        p += size;
    }
    Ok(boxes)
}

fn make_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    let total = 8 + payload.len();
    if total <= u32::MAX as usize {
        out.extend_from_slice(&(total as u32).to_be_bytes());
        out.extend_from_slice(typ);
    } else {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(&(total as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

struct Iinf {
    version: u8,
    flags: [u8; 3],
    entries: Vec<(u32, Vec<u8>)>,
}

fn parse_infe(payload: &[u8]) -> Option<(u32, Option<[u8; 4]>, &[u8])> {
    if payload.len() < 8 {
        return None;
    }
    let version = payload[0];
    if version >= 3 {
        if payload.len() < 14 {
            return None;
        }
        let id = be32(&payload[4..8]);
        let mut ty = [0u8; 4];
        ty.copy_from_slice(&payload[10..14]);
        Some((id, Some(ty), &payload[14..]))
    } else if version == 2 {
        if payload.len() < 12 {
            return None;
        }
        let id = be16(&payload[4..6]) as u32;
        let mut ty = [0u8; 4];
        ty.copy_from_slice(&payload[8..12]);
        Some((id, Some(ty), &payload[12..]))
    } else {
        let id = be16(&payload[4..6]) as u32;
        Some((id, None, &payload[8..]))
    }
}

fn parse_iinf(data: &[u8], b: &RawBox) -> Result<Iinf, String> {
    let payload = &data[b.payload_start..b.end];
    if payload.len() < 6 {
        return Err("Invalid iinf box".into());
    }
    let version = payload[0];
    let flags = [payload[1], payload[2], payload[3]];
    let (count_width, mut pos) = if version == 0 {
        (2usize, 6usize)
    } else {
        (4usize, 8usize)
    };
    let count = if count_width == 2 {
        be16(&payload[4..6]) as usize
    } else {
        if payload.len() < 8 {
            return Err("Invalid iinf box".into());
        }
        be32(&payload[4..8]) as usize
    };
    let children = raw_boxes(payload, pos, payload.len())?;
    let mut entries = Vec::new();
    for child in children {
        if &child.typ != b"infe" {
            continue;
        }
        let raw = payload[child.start..child.end].to_vec();
        let infe_payload = &payload[child.payload_start..child.end];
        if let Some((id, _, _)) = parse_infe(infe_payload) {
            entries.push((id, raw));
        }
    }
    pos = 0;
    let _ = pos;
    if count > entries.len() + 1024 {
        return Err("Invalid iinf entry count".into());
    }
    Ok(Iinf {
        version,
        flags,
        entries,
    })
}

fn serialize_iinf(iinf: &Iinf) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.push(iinf.version);
    payload.extend_from_slice(&iinf.flags);
    if iinf.version == 0 {
        payload.extend_from_slice(&(iinf.entries.len() as u16).to_be_bytes());
    } else {
        payload.extend_from_slice(&(iinf.entries.len() as u32).to_be_bytes());
    }
    for (_, raw) in &iinf.entries {
        payload.extend_from_slice(raw);
    }
    make_box(b"iinf", &payload)
}

#[derive(Clone, Debug)]
struct Extent {
    index: Option<u64>,
    offset: u64,
    length: u64,
}

#[derive(Clone, Debug)]
struct IlocItem {
    id: u32,
    method: u8,
    data_ref_index: u16,
    base_offset: u64,
    extents: Vec<Extent>,
}

struct Iloc {
    version: u8,
    flags: [u8; 3],
    index_size: usize,
    items: Vec<IlocItem>,
}

fn parse_iloc(data: &[u8], b: &RawBox) -> Result<Iloc, String> {
    let payload = &data[b.payload_start..b.end];
    if payload.len() < 8 {
        return Err("Invalid iloc box".into());
    }
    let version = payload[0];
    let flags = [payload[1], payload[2], payload[3]];
    let offset_size = (payload[4] >> 4) as usize;
    let length_size = (payload[4] & 0x0F) as usize;
    let base_offset_size = (payload[5] >> 4) as usize;
    let index_size = if version == 1 || version == 2 {
        (payload[5] & 0x0F) as usize
    } else {
        0
    };
    let mut pos = 6usize;
    let item_count = if version < 2 {
        read_n(payload, &mut pos, 2)? as usize
    } else {
        read_n(payload, &mut pos, 4)? as usize
    };
    let mut items = Vec::new();
    for _ in 0..item_count {
        let id = if version < 2 {
            read_n(payload, &mut pos, 2)? as u32
        } else {
            read_n(payload, &mut pos, 4)? as u32
        };
        let mut method = 0u8;
        if version == 1 || version == 2 {
            let m = read_n(payload, &mut pos, 2)?;
            method = (m & 0x0F) as u8;
        }
        let data_ref_index = read_n(payload, &mut pos, 2)? as u16;
        let base_offset = read_n(payload, &mut pos, base_offset_size)?;
        let extent_count = read_n(payload, &mut pos, 2)? as usize;
        let mut extents = Vec::with_capacity(extent_count);
        for _ in 0..extent_count {
            let index = if (version == 1 || version == 2) && index_size > 0 {
                Some(read_n(payload, &mut pos, index_size)?)
            } else {
                None
            };
            let offset = read_n(payload, &mut pos, offset_size)?;
            let length = read_n(payload, &mut pos, length_size)?;
            extents.push(Extent {
                index,
                offset,
                length,
            });
        }
        items.push(IlocItem {
            id,
            method,
            data_ref_index,
            base_offset,
            extents,
        });
    }
    Ok(Iloc {
        version,
        flags,
        index_size: index_size.min(8),
        items,
    })
}

fn serialize_iloc(iloc: &Iloc, offsets: &HashMap<(usize, usize), u64>) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.push(iloc.version);
    payload.extend_from_slice(&iloc.flags);
    payload.push(0x88);
    payload.push(iloc.index_size as u8);
    if iloc.version < 2 {
        payload.extend_from_slice(&(iloc.items.len() as u16).to_be_bytes());
    } else {
        payload.extend_from_slice(&(iloc.items.len() as u32).to_be_bytes());
    }
    for (ii, item) in iloc.items.iter().enumerate() {
        if iloc.version < 2 {
            payload.extend_from_slice(&(item.id as u16).to_be_bytes());
        } else {
            payload.extend_from_slice(&item.id.to_be_bytes());
        }
        if iloc.version == 1 || iloc.version == 2 {
            payload.extend_from_slice(&(item.method as u16).to_be_bytes());
        }
        payload.extend_from_slice(&item.data_ref_index.to_be_bytes());
        payload.extend_from_slice(&(item.extents.len() as u16).to_be_bytes());
        for (ei, ext) in item.extents.iter().enumerate() {
            if (iloc.version == 1 || iloc.version == 2) && iloc.index_size > 0 {
                write_n(&mut payload, ext.index.unwrap_or(0), iloc.index_size);
            }
            let off = offsets.get(&(ii, ei)).copied().unwrap_or(0);
            write_n(&mut payload, off, 8);
            write_n(&mut payload, ext.length, 8);
        }
    }
    make_box(b"iloc", &payload)
}

fn filter_iref(payload: &[u8], meta_ids: &HashSet<u32>) -> Result<Option<Vec<u8>>, String> {
    if payload.len() < 4 {
        return Err("Invalid iref".into());
    }
    let prefix = &payload[0..4];
    let children = raw_boxes(payload, 4, payload.len())?;
    let mut out_children = Vec::new();
    for child in children {
        let p = &payload[child.payload_start..child.end];
        if p.len() < 4 {
            out_children.extend_from_slice(&payload[child.start..child.end]);
            continue;
        }
        let from_id = be16(&p[0..2]) as u32;
        let count = be16(&p[2..4]) as usize;
        if p.len() < 4 + count * 2 {
            out_children.extend_from_slice(&payload[child.start..child.end]);
            continue;
        }
        if meta_ids.contains(&from_id) {
            continue;
        }
        let mut ids = Vec::new();
        for i in 0..count {
            let id = be16(&p[4 + i * 2..6 + i * 2]) as u32;
            if !meta_ids.contains(&id) {
                ids.push(id as u16);
            }
        }
        if ids.is_empty() {
            continue;
        }
        let mut new_payload = Vec::new();
        new_payload.extend_from_slice(&(from_id as u16).to_be_bytes());
        new_payload.extend_from_slice(&(ids.len() as u16).to_be_bytes());
        for id in ids {
            new_payload.extend_from_slice(&id.to_be_bytes());
        }
        let b = make_box(&child.typ, &new_payload);
        out_children.extend_from_slice(&b);
    }
    if out_children.is_empty() {
        return Ok(None);
    }
    let mut payload_new = Vec::new();
    payload_new.extend_from_slice(prefix);
    payload_new.extend_from_slice(&out_children);
    Ok(Some(make_box(b"iref", &payload_new)))
}

struct Interval {
    old_start: usize,
    len: usize,
    new_start: usize,
}

fn merge_intervals(mut raw: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    raw.retain(|(s, e)| e > s);
    raw.sort_by_key(|x| x.0);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in raw {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                if e > last.1 {
                    last.1 = e;
                }
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

fn build_packed(
    source: &[u8],
    base: usize,
    ranges: Vec<(usize, usize)>,
) -> (Vec<u8>, Vec<Interval>) {
    let merged = merge_intervals(ranges);
    let mut payload = Vec::new();
    let mut intervals = Vec::new();
    for (s, e) in merged {
        let new_start = payload.len();
        if base + e <= source.len() {
            payload.extend_from_slice(&source[base + s..base + e]);
        }
        intervals.push(Interval {
            old_start: s,
            len: e - s,
            new_start,
        });
    }
    (payload, intervals)
}

fn map_interval(intervals: &[Interval], start: usize, len: usize) -> Result<u64, String> {
    for it in intervals {
        if start >= it.old_start && start + len <= it.old_start + it.len {
            return Ok((it.new_start + (start - it.old_start)) as u64);
        }
    }
    Err("Item extent is outside media data".into())
}

enum MetaPiece {
    Raw(Vec<u8>),
    Iinf,
    Iloc,
    Iref,
    Idat,
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let tops = raw_boxes(data, 0, data.len())?;
    let meta = tops
        .iter()
        .find(|b| &b.typ == b"meta")
        .ok_or_else(|| "HEIF meta box not found".to_string())?;
    let mut removed = Vec::new();
    let mut top_kept: Vec<&[u8]> = Vec::new();
    let mut mdat_payloads: Vec<(usize, usize)> = Vec::new();
    for b in &tops {
        match &b.typ {
            b"meta" => {}
            b"mdat" => {
                mdat_payloads.push((b.payload_start, b.end));
            }
            b"uuid" => {
                push_unique(&mut removed, "XMP / UUID metadata");
            }
            b"udta" => {
                push_unique(&mut removed, "User data");
            }
            b"free" | b"skip" => {}
            _ => top_kept.push(&data[b.start..b.end]),
        }
    }
    if meta.payload_start + 4 > meta.end {
        return Err("Invalid meta box".into());
    }
    let meta_payload = &data[meta.payload_start..meta.end];
    let meta_prefix = &meta_payload[0..4];
    let meta_children = raw_boxes(data, meta.payload_start + 4, meta.end)?;

    let mut iinf_raw: Option<&RawBox> = None;
    let mut iloc_raw: Option<&RawBox> = None;
    let mut iref_raw: Option<&RawBox> = None;
    let mut idat_raw: Option<&RawBox> = None;
    for c in &meta_children {
        match &c.typ {
            b"iinf" => iinf_raw = Some(c),
            b"iloc" => iloc_raw = Some(c),
            b"iref" => iref_raw = Some(c),
            b"idat" => idat_raw = Some(c),
            _ => {}
        }
    }
    let iinf_raw = iinf_raw.ok_or_else(|| "HEIF iinf box missing".to_string())?;
    let iloc_raw = iloc_raw.ok_or_else(|| "HEIF iloc box missing".to_string())?;
    let iinf = parse_iinf(data, iinf_raw)?;
    let iloc = parse_iloc(data, iloc_raw)?;
    let idat_payload_start = idat_raw.map(|b| b.payload_start).unwrap_or(0);
    let idat_payload_end = idat_raw.map(|b| b.end).unwrap_or(0);

    let mut metadata_ids: HashSet<u32> = HashSet::new();
    let mut labels: HashMap<u32, &'static str> = HashMap::new();
    for (id, raw) in &iinf.entries {
        if raw.len() < 12 {
            continue;
        }
        if let Some((_, ty, rest)) = parse_infe(&raw[8..]) {
            let lower: Vec<u8> = rest.iter().map(|b| b.to_ascii_lowercase()).collect();
            let has_xmp = lower.windows(3).any(|w| w == b"xmp")
                || lower.windows(3).any(|w| w == b"rdf")
                || lower.windows(3).any(|w| w == b"xml");
            let has_c2pa =
                lower.windows(4).any(|w| w == b"c2pa") || lower.windows(4).any(|w| w == b"jumb");
            let is_metadata = match ty {
                Some(t) if &t == b"Exif" => true,
                Some(t) if &t == b"jumb" || &t == b"c2pa" => true,
                Some(t) if &t == b"mime" && (has_xmp || has_c2pa) => true,
                Some(t) if &t == b"xml " => true,
                None => has_xmp || has_c2pa || lower.windows(4).any(|w| w == b"exif"),
                _ => false,
            };
            if is_metadata {
                metadata_ids.insert(*id);
                let label = if ty == Some(*b"Exif") || lower.windows(4).any(|w| w == b"exif") {
                    "EXIF"
                } else if matches!(ty, Some(t) if &t == b"jumb" || &t == b"c2pa")
                    || (has_c2pa && !has_xmp)
                {
                    "Content credentials (C2PA)"
                } else {
                    "XMP"
                };
                labels.insert(*id, label);
            }
        }
    }

    let mut extra_changed = false;
    for c in &meta_children {
        match &c.typ {
            b"xml " | b"bxml" => {
                push_unique(&mut removed, "XMP");
                extra_changed = true;
            }
            b"uuid" => {
                push_unique(&mut removed, "XMP / UUID metadata");
                extra_changed = true;
            }
            b"ilst" => {
                push_unique(&mut removed, "Metadata container");
                extra_changed = true;
            }
            _ => {}
        }
    }
    for id in metadata_ids.iter() {
        if let Some(l) = labels.get(id) {
            push_unique(&mut removed, *l);
        }
    }

    if metadata_ids.is_empty() && !extra_changed && removed.is_empty() {
        return Ok((data.to_vec(), removed));
    }

    let new_iinf = Iinf {
        version: iinf.version,
        flags: iinf.flags,
        entries: iinf
            .entries
            .iter()
            .filter(|(id, _)| !metadata_ids.contains(id))
            .cloned()
            .collect(),
    };

    let mut kept_items = Vec::new();
    for item in iloc.items {
        if !metadata_ids.contains(&item.id) {
            kept_items.push(item);
        }
    }

    let mut mdat_requests: Vec<(usize, usize)> = Vec::new();
    let mut idat_requests: Vec<(usize, usize)> = Vec::new();
    for item in &kept_items {
        match item.method {
            0 => {
                for ext in &item.extents {
                    if ext.length == 0 {
                        continue;
                    }
                    let start = item
                        .base_offset
                        .checked_add(ext.offset)
                        .ok_or_else(|| "Extent offset overflow".to_string())?
                        as usize;
                    let len = ext.length as usize;
                    let end = start
                        .checked_add(len)
                        .ok_or_else(|| "Extent length overflow".to_string())?;
                    if !mdat_payloads.iter().any(|(s, e)| start >= *s && end <= *e) {
                        return Err("Item data points outside mdat".into());
                    }
                    mdat_requests.push((start, end));
                }
            }
            1 => {
                for ext in &item.extents {
                    if ext.length == 0 {
                        continue;
                    }
                    let rel = item
                        .base_offset
                        .checked_add(ext.offset)
                        .ok_or_else(|| "Extent offset overflow".to_string())?
                        as usize;
                    let len = ext.length as usize;
                    let end = rel
                        .checked_add(len)
                        .ok_or_else(|| "Extent length overflow".to_string())?;
                    if idat_raw.is_none() || rel + len > (idat_payload_end - idat_payload_start) {
                        return Err("Item data points outside idat".into());
                    }
                    idat_requests.push((rel, end));
                }
            }
            2 => {
                if item.extents.iter().any(|e| e.length > 0) {
                    return Err("Unsupported iloc construction method".into());
                }
            }
            _ => return Err("Unsupported iloc construction method".into()),
        }
    }

    let idat_payload_old = if let Some(b) = idat_raw {
        &data[b.payload_start..b.end]
    } else {
        &[][..]
    };
    let (new_idat_payload, idat_intervals) = build_packed(idat_payload_old, 0, idat_requests);
    let mut mdat_requests_abs = Vec::new();
    for (s, e) in mdat_requests {
        mdat_requests_abs.push((s, e));
    }
    let mut new_mdat_payload = Vec::new();
    let mut mdat_intervals_abs: Vec<Interval> = Vec::new();
    for (ps, pe) in &mdat_payloads {
        let local: Vec<(usize, usize)> = mdat_requests_abs
            .iter()
            .filter(|(s, e)| s >= ps && e <= pe)
            .map(|(s, e)| (s - ps, e - ps))
            .collect();
        let (payload, intervals) = build_packed(data, *ps, local);
        let base_rel = new_mdat_payload.len();
        new_mdat_payload.extend_from_slice(&payload);
        for it in intervals {
            mdat_intervals_abs.push(Interval {
                old_start: *ps + it.old_start,
                len: it.len,
                new_start: base_rel + it.new_start,
            });
        }
    }

    let mut out_items: Vec<IlocItem> = Vec::new();
    let mut rel_offsets: Vec<Vec<Option<u64>>> = Vec::new();
    let mut any_method2 = false;
    for item in kept_items {
        let mut rels = Vec::new();
        for ext in &item.extents {
            if ext.length == 0 {
                rels.push(Some(0));
                continue;
            }
            match item.method {
                0 => {
                    let start = (item.base_offset + ext.offset) as usize;
                    let len = ext.length as usize;
                    let rel = map_interval(&mdat_intervals_abs, start, len)?;
                    rels.push(Some(rel));
                }
                1 => {
                    let start = (item.base_offset + ext.offset) as usize;
                    let len = ext.length as usize;
                    let rel = map_interval(&idat_intervals, start, len)?;
                    rels.push(Some(rel));
                }
                2 => {
                    any_method2 = true;
                    rels.push(Some(0));
                }
                _ => rels.push(Some(0)),
            }
        }
        let mut normalized = item.clone();
        normalized.base_offset = 0;
        normalized.extents = item
            .extents
            .iter()
            .map(|e| Extent {
                index: e.index,
                offset: 0,
                length: e.length,
            })
            .collect();
        out_items.push(normalized);
        rel_offsets.push(rels);
    }
    if any_method2 {
        return Err("Unsupported iloc construction method".into());
    }

    let new_iloc = Iloc {
        version: iloc.version,
        flags: iloc.flags,
        index_size: iloc.index_size,
        items: out_items,
    };

    let new_iinf_bytes = serialize_iinf(&new_iinf);
    let new_iref_box = if let Some(b) = iref_raw {
        let payload = &data[b.payload_start..b.end];
        filter_iref(payload, &metadata_ids)?
    } else {
        None
    };

    let placeholder_offsets: HashMap<(usize, usize), u64> = HashMap::new();
    let placeholder_iloc = serialize_iloc(&new_iloc, &placeholder_offsets);

    let mut pieces: Vec<MetaPiece> = Vec::new();
    let mut inserted_iinf = false;
    let mut inserted_iloc = false;
    for c in &meta_children {
        match &c.typ {
            b"iinf" => {
                pieces.push(MetaPiece::Iinf);
                inserted_iinf = true;
            }
            b"iloc" => {
                pieces.push(MetaPiece::Iloc);
                inserted_iloc = true;
            }
            b"iref" => {
                pieces.push(MetaPiece::Iref);
            }
            b"idat" => {
                if !new_idat_payload.is_empty() {
                    pieces.push(MetaPiece::Idat);
                }
            }
            b"xml " | b"bxml" | b"uuid" | b"ilst" => {}
            _ => pieces.push(MetaPiece::Raw(data[c.start..c.end].to_vec())),
        }
    }
    if !inserted_iinf {
        pieces.push(MetaPiece::Raw(new_iinf_bytes.clone()));
    }
    if !inserted_iloc {
        pieces.push(MetaPiece::Raw(placeholder_iloc.clone()));
    }

    let build_meta = |iloc_bytes: &[u8],
                      iinf_bytes: &[u8],
                      iref_box: &Option<Vec<u8>>,
                      idat_payload: &[u8]|
     -> Vec<u8> {
        let mut children = Vec::new();
        for piece in &pieces {
            match piece {
                MetaPiece::Raw(b) => children.extend_from_slice(b),
                MetaPiece::Iinf => children.extend_from_slice(iinf_bytes),
                MetaPiece::Iloc => children.extend_from_slice(iloc_bytes),
                MetaPiece::Iref => {
                    if let Some(ib) = iref_box {
                        children.extend_from_slice(ib);
                    }
                }
                MetaPiece::Idat => {
                    if !idat_payload.is_empty() {
                        children.extend_from_slice(&make_box(b"idat", idat_payload));
                    }
                }
            }
        }
        let mut payload = Vec::with_capacity(4 + children.len());
        payload.extend_from_slice(meta_prefix);
        payload.extend_from_slice(&children);
        make_box(b"meta", &payload)
    };

    let meta_probe = build_meta(
        &placeholder_iloc,
        &new_iinf_bytes,
        &new_iref_box,
        &new_idat_payload,
    );
    let top_size: usize = top_kept.iter().map(|b| b.len()).sum();
    let mdat_payload_abs = (top_size + meta_probe.len() + 8) as u64;

    let mut final_offsets: HashMap<(usize, usize), u64> = HashMap::new();
    for (ii, item) in new_iloc.items.iter().enumerate() {
        for (ei, _) in item.extents.iter().enumerate() {
            let rel = rel_offsets[ii][ei].unwrap_or(0);
            let val = if item.method == 0 {
                if item.extents[ei].length == 0 {
                    0
                } else {
                    mdat_payload_abs + rel
                }
            } else if item.method == 1 {
                rel
            } else {
                0
            };
            final_offsets.insert((ii, ei), val);
        }
    }
    let final_iloc = serialize_iloc(&new_iloc, &final_offsets);
    let final_meta = build_meta(
        &final_iloc,
        &new_iinf_bytes,
        &new_iref_box,
        &new_idat_payload,
    );
    if final_meta.len() != meta_probe.len() {
        return Err("Internal HEIF layout mismatch".into());
    }

    let mut out = Vec::new();
    for b in top_kept {
        out.extend_from_slice(b);
    }
    out.extend_from_slice(&final_meta);
    if !new_mdat_payload.is_empty() || !mdat_payloads.is_empty() {
        out.extend_from_slice(&make_box(b"mdat", &new_mdat_payload));
    }
    Ok((out, removed))
}

#[cfg(test)]
fn fullbox(version: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![version, 0, 0, 0];
    v.extend_from_slice(body);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn infe_v2(id: u16, item_type: &[u8; 4], name: &[u8], extra: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&id.to_be_bytes());
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(item_type);
        body.extend_from_slice(name);
        body.push(0);
        body.extend_from_slice(extra);
        make_box(b"infe", &fullbox(2, &body))
    }

    fn build_sample(iloc_offsets: [u32; 2]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let primary = b"PRIMARY-IMAGE-DATA".to_vec();
        let secret_exif = b"MM\0\x2aGPS-SECRET-EXIF-DATA".to_vec();
        let mdat_payload = [primary.clone(), secret_exif.clone()].concat();
        let iinf = make_box(
            b"iinf",
            &fullbox(0, &{
                let mut b = Vec::new();
                b.extend_from_slice(&2u16.to_be_bytes());
                b.extend_from_slice(&infe_v2(1, b"av01", b"Primary", &[]));
                b.extend_from_slice(&infe_v2(2, b"Exif", b"", b"application/octet-stream\0"));
                b
            }),
        );
        let mut iloc_body = Vec::new();
        iloc_body.extend_from_slice(&2u16.to_be_bytes());
        for (id, off, len) in [
            (1u16, iloc_offsets[0], primary.len() as u32),
            (2u16, iloc_offsets[1], secret_exif.len() as u32),
        ] {
            iloc_body.extend_from_slice(&id.to_be_bytes());
            iloc_body.extend_from_slice(&0u16.to_be_bytes());
            iloc_body.extend_from_slice(&1u16.to_be_bytes());
            iloc_body.extend_from_slice(&off.to_be_bytes());
            iloc_body.extend_from_slice(&len.to_be_bytes());
        }
        let mut iloc_payload = fullbox(0, &[]);
        iloc_payload.extend_from_slice(&[0x44, 0x00]);
        iloc_payload.extend_from_slice(&iloc_body);
        let iloc = make_box(b"iloc", &iloc_payload);
        let mut cdsc_payload = Vec::new();
        cdsc_payload.extend_from_slice(&2u16.to_be_bytes());
        cdsc_payload.extend_from_slice(&1u16.to_be_bytes());
        cdsc_payload.extend_from_slice(&1u16.to_be_bytes());
        let iref = make_box(
            b"iref",
            &[fullbox(0, &[]), make_box(b"cdsc", &cdsc_payload)].concat(),
        );
        let pitm_body = 1u16.to_be_bytes().to_vec();
        let pitm = make_box(b"pitm", &fullbox(0, &pitm_body));
        let mut hdlr_body = Vec::new();
        hdlr_body.extend_from_slice(&0u32.to_be_bytes());
        hdlr_body.extend_from_slice(b"pict");
        hdlr_body.extend_from_slice(&[0u8; 12]);
        let hdlr = make_box(b"hdlr", &fullbox(0, &hdlr_body));
        let meta = make_box(
            b"meta",
            &[fullbox(0, &[]), hdlr, pitm, iinf, iloc, iref].concat(),
        );
        let ftyp = make_box(b"ftyp", b"avif\0\0\0\0mif1avif");
        let file = [ftyp.clone(), meta.clone(), make_box(b"mdat", &mdat_payload)].concat();
        (file, primary, secret_exif)
    }

    #[test]
    fn removes_exif_item_compacts_mdat_and_keeps_primary() {
        let probe = build_sample([0, 0]).0;
        let primary_len = b"PRIMARY-IMAGE-DATA".len();
        let secret_len = b"MM\0\x2aGPS-SECRET-EXIF-DATA".len();
        let mdat_size = 8 + primary_len + secret_len;
        let meta_size = probe.len() - 24 - mdat_size;
        let payload_start = 24 + meta_size + 8;
        let offsets = [payload_start as u32, (payload_start + primary_len) as u32];
        let (sample, primary, secret) = build_sample(offsets);

        let (clean, removed) = strip(&sample).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(!clean.windows(10).any(|w| w == b"GPS-SECRET"));
        assert!(clean.windows(7).any(|w| w == b"PRIMARY"));
        assert!(!clean.windows(6).any(|w| w == secret.as_slice()));
        assert!(clean.len() < sample.len());

        let tops = raw_boxes(&clean, 0, clean.len()).unwrap();
        let meta = tops.iter().find(|b| &b.typ == b"meta").unwrap();
        let mdat = tops.iter().find(|b| &b.typ == b"mdat").unwrap();
        let children = raw_boxes(&clean, meta.payload_start + 4, meta.end).unwrap();
        let iinf = children.iter().find(|b| &b.typ == b"iinf").unwrap();
        let parsed_iinf = parse_iinf(&clean, iinf).unwrap();
        assert_eq!(parsed_iinf.entries.len(), 1);
        let iloc_box = children.iter().find(|b| &b.typ == b"iloc").unwrap();
        let parsed_iloc = parse_iloc(&clean, iloc_box).unwrap();
        assert_eq!(parsed_iloc.items.len(), 1);
        let off = parsed_iloc.items[0].base_offset + parsed_iloc.items[0].extents[0].offset;
        assert_eq!(off as usize, mdat.payload_start);
        assert_eq!(
            &clean[off as usize..off as usize + primary.len()],
            primary.as_slice()
        );
        assert_eq!(mdat.end - mdat.payload_start, primary.len());
    }
}
