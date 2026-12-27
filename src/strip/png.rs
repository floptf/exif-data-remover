use super::push_unique;

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.len() < 8 || data[..8] != SIG {
        return Err("Invalid PNG signature".into());
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..8]);
    let mut removed = Vec::new();
    let mut i = 8usize;
    let mut saw_end = false;
    let mut keep_orientation = super::exif::png_orientation(data).filter(|o| (2..=8).contains(o));

    while i + 12 <= data.len() {
        let len = be32(&data[i..i + 4]) as usize;
        let typ = &data[i + 4..i + 8];
        let total = len
            .checked_add(12)
            .ok_or_else(|| "PNG chunk length overflow".to_string())?;
        if i + total > data.len() {
            return Err("Truncated PNG chunk".into());
        }
        let chunk_data = &data[i + 8..i + 8 + len];
        let mut keep = true;
        let mut label = String::new();
        match typ {
            b"tEXt" | b"zTXt" => {
                keep = false;
                let key = chunk_data.split(|&c| c == 0).next().unwrap_or(&[]);
                if key == b"XML:com.adobe.xmp" {
                    label = "XMP".into();
                } else {
                    label = "Text metadata".into();
                }
            }
            b"iTXt" => {
                keep = false;
                let key = chunk_data.split(|&c| c == 0).next().unwrap_or(&[]);
                if key == b"XML:com.adobe.xmp" {
                    label = "XMP".into();
                } else {
                    label = "Text metadata".into();
                }
            }
            b"eXIf" => {
                keep = false;
                label = "EXIF".into();
            }
            b"tIME" => {
                keep = false;
                label = "Timestamp".into();
            }
            b"dSIG" => {
                keep = false;
                label = "Digital signature".into();
            }
            b"caBX" => {
                keep = false;
                label = "Content credentials (C2PA)".into();
            }
            b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"cICP" | b"mDCv" | b"cLLi" | b"tRNS"
            | b"acTL" | b"fcTL" | b"fdAT" => {}
            _ => {
                let ancillary = typ[0] & 0x20 != 0;
                if ancillary {
                    keep = false;
                    label = "PNG metadata".into();
                }
            }
        }
        if keep {
            out.extend_from_slice(&data[i..i + total]);
            if typ == b"IHDR" {
                if let Some(o) = keep_orientation.take() {
                    out.extend_from_slice(&super::exif::png_exif_chunk(o));
                }
            }
        } else {
            push_unique(&mut removed, label);
        }
        i += total;
        if typ == b"IEND" {
            saw_end = true;
            break;
        }
    }
    if !saw_end {
        return Err("Incomplete PNG file".into());
    }
    Ok((out, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, RgbImage};
    use std::io::Cursor;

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

    fn make_chunk(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
        let mut crc_input = Vec::new();
        crc_input.extend_from_slice(typ);
        crc_input.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        out
    }

    fn sample_png() -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(20, 20, |x, y| {
            image::Rgb([(x * 11) as u8, (y * 13) as u8, 90])
        }));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    fn insert_before_iend(png: &[u8], chunk: &[u8]) -> Vec<u8> {
        let pos = png.len() - 12;
        let mut out = Vec::new();
        out.extend_from_slice(&png[..pos]);
        out.extend_from_slice(chunk);
        out.extend_from_slice(&png[pos..]);
        out
    }

    #[test]
    fn removes_text_exif_and_time_chunks() {
        let png = sample_png();
        let tainted = insert_before_iend(&png, &make_chunk(b"tEXt", b"Author\0secret author"));
        let tainted = insert_before_iend(&tainted, &make_chunk(b"eXIf", b"MM\0\x2aGPS"));
        let tainted = insert_before_iend(
            &tainted,
            &make_chunk(b"tIME", &[7, 234, 12, 25, 10, 30, 15]),
        );
        let tainted = insert_before_iend(
            &tainted,
            &make_chunk(
                b"iTXt",
                b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta>secret</x:xmpmeta>",
            ),
        );
        let tainted = insert_before_iend(
            &tainted,
            &make_chunk(
                b"caBX",
                b"\0\0\0\x1cjumb\0\0\0\x1ejumdc2pa\x03c2pa.actions ChatGPT secret",
            ),
        );
        let tainted = insert_before_iend(
            &tainted,
            &make_chunk(b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 1]),
        );

        let (clean, removed) = strip(&tainted).unwrap();
        assert!(removed.iter().any(|x| x == "Text metadata"));
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(removed.iter().any(|x| x == "Timestamp"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(removed.iter().any(|x| x == "Content credentials (C2PA)"));
        assert!(removed.iter().any(|x| x == "PNG metadata"));
        assert!(!clean.windows(4).any(|w| w == b"pHYs"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert!(!clean.windows(4).any(|w| w == b"caBX"));
        let decoded = image::load_from_memory(&clean).unwrap();
        assert_eq!(
            decoded.to_rgba8(),
            image::load_from_memory(&png).unwrap().to_rgba8()
        );
    }

    #[test]
    fn keeps_orientation_without_personal_png_metadata() {
        let png = sample_png();
        let exif = crate::strip::exif::minimal_orientation_tiff(8);
        let tainted = insert_before_iend(&png, &make_chunk(b"eXIf", &exif));
        let tainted = insert_before_iend(&tainted, &make_chunk(b"tEXt", b"Author\0secret author"));
        let (clean, removed) = strip(&tainted).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(removed.iter().any(|x| x == "Text metadata"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert_eq!(crate::strip::exif::png_orientation(&clean), Some(8));
        assert_eq!(&clean[37..41], b"eXIf");
        let decoded = image::load_from_memory(&clean).unwrap();
        assert_eq!(
            decoded.to_rgba8(),
            image::load_from_memory(&png).unwrap().to_rgba8()
        );
    }

    #[test]
    fn keeps_clean_png_identical() {
        let png = sample_png();
        let (clean, removed) = strip(&png).unwrap();
        assert!(removed.is_empty());
        assert_eq!(clean, png);
    }
}
