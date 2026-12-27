use super::push_unique;

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return Err("Invalid WebP signature".into());
    }
    let riff_end = (le32(&data[4..8]) as usize)
        .checked_add(8)
        .ok_or_else(|| "Invalid RIFF size".to_string())?;
    let end = riff_end.min(data.len());
    if end < 12 {
        return Err("Truncated WebP file".into());
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"WEBP");
    let mut removed = Vec::new();
    let mut i = 12usize;
    let mut keep_orientation = super::exif::webp_orientation(data).filter(|o| (2..=8).contains(o));

    while i + 8 <= end {
        let fourcc = &data[i..i + 4];
        let size = le32(&data[i + 4..i + 8]) as usize;
        let data_start = i + 8;
        let data_end = data_start
            .checked_add(size)
            .ok_or_else(|| "WebP chunk overflow".to_string())?;
        if data_end > end {
            return Err("Truncated WebP chunk".into());
        }
        let padded_end = data_end + (size & 1);
        let chunk = &data[data_start..data_end];
        let mut keep = false;
        let mut payload = Vec::new();
        match fourcc {
            b"VP8X" => {
                keep = true;
                payload.extend_from_slice(chunk);
                if let Some(flag) = payload.first_mut() {
                    if *flag & 0x08 != 0 {
                        push_unique(&mut removed, "EXIF");
                    }
                    if *flag & 0x04 != 0 {
                        push_unique(&mut removed, "XMP");
                    }
                    *flag &= !0x0C;
                    if keep_orientation.is_some() {
                        *flag |= 0x08;
                    }
                }
            }
            b"ICCP" | b"ANIM" | b"ANMF" | b"ALPH" | b"VP8 " | b"VP8L" => {
                keep = true;
                payload.extend_from_slice(chunk);
            }
            b"EXIF" => {
                push_unique(&mut removed, "EXIF");
            }
            b"XMP " => {
                push_unique(&mut removed, "XMP");
            }
            _ => {
                push_unique(&mut removed, "Auxiliary chunk");
            }
        }
        if keep {
            out.extend_from_slice(fourcc);
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&payload);
            if payload.len() & 1 == 1 {
                out.push(0);
            }
        }
        i = padded_end;
    }
    if let Some(o) = keep_orientation.take() {
        out.extend_from_slice(&super::exif::webp_exif_chunk(o));
    }

    let riff_size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok((out, removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(fourcc);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(b"WEBP");
        for c in chunks {
            body.extend_from_slice(c);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn strips_exif_xmp_and_updates_vp8x_flags() {
        let vp8x = chunk(b"VP8X", &[0x2C, 0, 0, 0, 15, 0, 0, 15, 0, 0]);
        let icc = chunk(b"ICCP", b"fake-icc-profile");
        let exif = chunk(b"EXIF", b"MM\0\x2aGPS secret");
        let xmp = chunk(b"XMP ", b"<x:xmpmeta>secret</x:xmpmeta>");
        let image = chunk(b"VP8L", &[0x2F, 1, 2, 3, 4]);
        let webp = riff(&[vp8x, icc, exif, xmp, image]);

        let (clean, removed) = strip(&webp).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert_eq!(&clean[0..4], b"RIFF");
        assert_eq!(&clean[8..12], b"WEBP");
        let riff_size = le32(&clean[4..8]) as usize + 8;
        assert_eq!(riff_size, clean.len());
        let vp8x_index = clean.windows(4).position(|w| w == b"VP8X").unwrap();
        assert_eq!(clean[vp8x_index + 8] & 0x0C, 0);
        assert_eq!(clean[vp8x_index + 8] & 0x20, 0x20);
        assert!(clean.windows(4).any(|w| w == b"ICCP"));
        assert!(clean.windows(4).any(|w| w == b"VP8L"));
        assert!(!clean.windows(4).any(|w| w == b"EXIF"));
        assert!(!clean.windows(4).any(|w| w == b"XMP "));
    }

    #[test]
    fn keeps_orientation_without_personal_webp_metadata() {
        let vp8x = chunk(b"VP8X", &[0x08, 0, 0, 0, 15, 0, 0, 15, 0, 0]);
        let exif = crate::strip::exif::webp_exif_chunk(6);
        let xmp = chunk(b"XMP ", b"<x:xmpmeta>secret</x:xmpmeta>");
        let image = chunk(b"VP8L", &[0x2F, 1, 2, 3, 4]);
        let webp = riff(&[vp8x, exif, xmp, image]);

        let (clean, removed) = strip(&webp).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert_eq!(crate::strip::exif::webp_orientation(&clean), Some(6));
        let riff_size = le32(&clean[4..8]) as usize + 8;
        assert_eq!(riff_size, clean.len());
        let vp8x_index = clean.windows(4).position(|w| w == b"VP8X").unwrap();
        assert_eq!(clean[vp8x_index + 8] & 0x08, 0x08);
        assert_eq!(clean[vp8x_index + 8] & 0x04, 0);
        assert!(clean.windows(4).any(|w| w == b"VP8L"));
    }

    #[test]
    fn keeps_clean_webp_identical() {
        let vp8x = chunk(b"VP8X", &[0x00, 0, 0, 0, 15, 0, 0, 15, 0, 0]);
        let image = chunk(b"VP8L", &[0x2F, 1, 2, 3, 4]);
        let webp = riff(&[vp8x, image]);
        let (clean, removed) = strip(&webp).unwrap();
        assert!(removed.is_empty());
        assert_eq!(clean, webp);
    }
}
