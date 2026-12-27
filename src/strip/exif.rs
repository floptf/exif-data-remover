use super::Format;

fn reads_le(tiff: &[u8]) -> Option<bool> {
    match tiff.get(0..2)? {
        b"II" => Some(true),
        b"MM" => Some(false),
        _ => None,
    }
}

fn u16_at(tiff: &[u8], off: usize, le: bool) -> Option<u16> {
    let b = tiff.get(off..off + 2)?;
    Some(if le {
        u16::from_le_bytes([b[0], b[1]])
    } else {
        u16::from_be_bytes([b[0], b[1]])
    })
}

fn u32_at(tiff: &[u8], off: usize, le: bool) -> Option<u32> {
    let b = tiff.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    } else {
        u32::from_be_bytes([b[0], b[1], b[2], b[3]])
    })
}

pub fn parse_tiff_orientation(tiff: &[u8]) -> Option<u16> {
    let le = reads_le(tiff)?;
    if u16_at(tiff, 2, le)? != 42 {
        return None;
    }
    let ifd = u32_at(tiff, 4, le)? as usize;
    let count = u16_at(tiff, ifd, le)? as usize;
    for idx in 0..count {
        let entry = ifd.checked_add(2)?.checked_add(idx.checked_mul(12)?)?;
        if u16_at(tiff, entry, le)? != 0x0112 {
            continue;
        }
        let kind = u16_at(tiff, entry + 2, le)?;
        let units = u32_at(tiff, entry + 4, le)?;
        if kind == 3 && units >= 1 {
            let value = u16_at(tiff, entry + 8, le)?;
            if (1..=8).contains(&value) {
                return Some(value);
            }
        }
        return None;
    }
    None
}

pub fn payload_orientation(payload: &[u8]) -> Option<u16> {
    let tiff = payload.strip_prefix(b"Exif\0\0").unwrap_or(payload);
    parse_tiff_orientation(tiff)
}

pub fn jpeg_orientation(data: &[u8]) -> Option<u16> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            return None;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        let marker = *data.get(i)?;
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        let len = u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]) as usize;
        if len < 2 || i + len > data.len() {
            return None;
        }
        if marker == 0xE1 {
            let payload = &data[i + 2..i + len];
            if payload.starts_with(b"Exif\0\0") {
                if let Some(o) = parse_tiff_orientation(&payload[6..]) {
                    return Some(o);
                }
            }
        }
        i += len;
    }
    None
}

pub fn png_orientation(data: &[u8]) -> Option<u16> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.len() < 8 || data[..8] != SIG {
        return None;
    }
    let mut i = 8usize;
    while i + 12 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let typ = &data[i + 4..i + 8];
        let end = i.checked_add(12)?.checked_add(len)?;
        if end > data.len() {
            return None;
        }
        if typ == b"eXIf" {
            return payload_orientation(&data[i + 8..i + 8 + len]);
        }
        if typ == b"IEND" {
            return None;
        }
        i = end;
    }
    None
}

pub fn webp_orientation(data: &[u8]) -> Option<u16> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let riff_end = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let end = riff_end.saturating_add(8).min(data.len());
    let mut i = 12usize;
    while i + 8 <= end {
        let fourcc = &data[i..i + 4];
        let size =
            u32::from_le_bytes([data[i + 4], data[i + 5], data[i + 6], data[i + 7]]) as usize;
        let start = i + 8;
        let data_end = start.checked_add(size)?;
        if data_end > end {
            return None;
        }
        if fourcc == b"EXIF" {
            return payload_orientation(&data[start..data_end]);
        }
        i = data_end + (size & 1);
    }
    None
}

pub fn orientation_for(format: Format, data: &[u8]) -> Option<u16> {
    let o = match format {
        Format::Jpeg => jpeg_orientation(data),
        Format::Png => png_orientation(data),
        Format::WebP => webp_orientation(data),
        _ => None,
    }?;
    if (2..=8).contains(&o) {
        Some(o)
    } else {
        None
    }
}

pub fn minimal_orientation_tiff(o: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(26);
    v.extend_from_slice(b"MM\0\x2a");
    v.extend_from_slice(&8u32.to_be_bytes());
    v.extend_from_slice(&1u16.to_be_bytes());
    v.extend_from_slice(&0x0112u16.to_be_bytes());
    v.extend_from_slice(&3u16.to_be_bytes());
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(&o.to_be_bytes());
    v.extend_from_slice(&[0u8; 2]);
    v.extend_from_slice(&0u32.to_be_bytes());
    v
}

pub fn jpeg_app1_segment(o: u16) -> Vec<u8> {
    let tiff = minimal_orientation_tiff(o);
    let mut out = vec![0xFF, 0xE1];
    out.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

pub fn png_exif_chunk(o: u16) -> Vec<u8> {
    let payload = minimal_orientation_tiff(o);
    let mut out = Vec::with_capacity(payload.len() + 12);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(b"eXIf");
    out.extend_from_slice(&payload);
    let mut crc_input = Vec::with_capacity(4 + payload.len());
    crc_input.extend_from_slice(b"eXIf");
    crc_input.extend_from_slice(&payload);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

pub fn webp_exif_chunk(o: u16) -> Vec<u8> {
    let payload = minimal_orientation_tiff(o);
    let mut out = Vec::with_capacity(payload.len() + 9);
    out.extend_from_slice(b"EXIF");
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    if payload.len() & 1 == 1 {
        out.push(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_orientation_from_both_byte_orders() {
        let be = minimal_orientation_tiff(6);
        assert_eq!(parse_tiff_orientation(&be), Some(6));
        let mut le = be.clone();
        le[0] = b'I';
        le[1] = b'I';
        le[2..4].copy_from_slice(&42u16.to_le_bytes());
        le[4..8].copy_from_slice(&8u32.to_le_bytes());
        le[8..10].copy_from_slice(&1u16.to_le_bytes());
        le[10..12].copy_from_slice(&0x0112u16.to_le_bytes());
        le[12..14].copy_from_slice(&3u16.to_le_bytes());
        le[14..18].copy_from_slice(&1u32.to_le_bytes());
        le[18..20].copy_from_slice(&8u16.to_le_bytes());
        assert_eq!(parse_tiff_orientation(&le), Some(8));
        assert_eq!(parse_tiff_orientation(b"MM\0\x2aGPS"), None);
    }

    #[test]
    fn orientation_helpers_round_trip() {
        let seg = jpeg_app1_segment(3);
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend_from_slice(&seg);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 2]);
        assert_eq!(jpeg_orientation(&jpeg), Some(3));
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&png_exif_chunk(5));
        png.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
        assert_eq!(png_orientation(&png), Some(5));
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(&webp_exif_chunk(8));
        let size = (webp.len() - 8) as u32;
        webp[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(webp_orientation(&webp), Some(8));
    }
}
