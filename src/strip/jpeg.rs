use super::push_unique;

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return Err("Invalid JPEG signature".into());
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[0..2]);
    if let Some(o) = super::exif::jpeg_orientation(data).filter(|o| (2..=8).contains(o)) {
        out.extend_from_slice(&super::exif::jpeg_app1_segment(o));
    }
    let mut removed = Vec::new();
    let n = data.len();
    let mut i = 2usize;
    let mut saw_scan = false;
    let mut saw_end = false;

    while i < n {
        if data[i] != 0xFF {
            return Err("Invalid JPEG marker stream".into());
        }
        let marker_start = i;
        while i < n && data[i] == 0xFF {
            i += 1;
        }
        if i >= n {
            break;
        }
        let marker = data[i];
        i += 1;

        if marker == 0xD9 {
            out.extend_from_slice(&data[marker_start..i]);
            saw_end = true;
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            out.extend_from_slice(&data[marker_start..i]);
            continue;
        }
        if marker == 0xD8 {
            out.extend_from_slice(&data[marker_start..i]);
            continue;
        }
        if i + 2 > n {
            return Err("Truncated JPEG segment".into());
        }
        let len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if len < 2 || i + len > n {
            return Err("Invalid JPEG segment length".into());
        }
        let seg_end = i + len;
        let payload = &data[i + 2..seg_end];

        if marker == 0xDA {
            out.extend_from_slice(&data[marker_start..seg_end]);
            i = seg_end;
            let scan_start = i;
            while i < n {
                if data[i] == 0xFF {
                    if i + 1 >= n {
                        i = n;
                        break;
                    }
                    let next = data[i + 1];
                    if next == 0x00 {
                        i += 2;
                        continue;
                    }
                    if next == 0xFF {
                        i += 1;
                        continue;
                    }
                    if (0xD0..=0xD7).contains(&next) {
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            out.extend_from_slice(&data[scan_start..i]);
            saw_scan = true;
            continue;
        }

        let mut strip = false;
        let mut label = String::new();
        match marker {
            0xE0 => {
                strip = true;
                if payload.starts_with(b"JFIF\0") {
                    label = "JFIF header".into();
                } else {
                    label = "APP0 metadata".into();
                }
            }
            0xE1 => {
                strip = true;
                if payload.starts_with(b"Exif\0\0") {
                    label = "EXIF".into();
                } else if payload.windows(18).any(|w| w == b"ns.adobe.com/xap/1")
                    || payload.windows(11).any(|w| w == b"ns.adobe.com")
                {
                    label = "XMP".into();
                } else {
                    label = "APP1 metadata".into();
                }
            }
            0xE2 => {
                if payload.starts_with(b"MPF\0") {
                    strip = true;
                    label = "MPF".into();
                } else if payload.starts_with(b"ICC_PROFILE\0") {
                    strip = false;
                } else {
                    strip = true;
                    label = "APP2 metadata".into();
                }
            }
            0xED => {
                strip = true;
                label = "IPTC / Photoshop".into();
            }
            0xFE => {
                strip = true;
                label = "Comment".into();
            }
            0xE3..=0xEC | 0xEF => {
                strip = true;
                label = format!("APP{} metadata", marker - 0xE0);
            }
            0xEE => {
                if payload.starts_with(b"Adobe") {
                    strip = false;
                } else {
                    strip = true;
                    label = "APP14 metadata".into();
                }
            }
            _ => {}
        }
        if strip {
            push_unique(&mut removed, label);
        } else {
            out.extend_from_slice(&data[marker_start..seg_end]);
        }
        i = seg_end;
    }

    if !saw_scan || !saw_end {
        return Err("Incomplete JPEG file".into());
    }
    Ok((out, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, RgbImage};
    use std::io::Cursor;

    fn sample_jpeg() -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(32, 24, |x, y| {
            image::Rgb([(x * 7) as u8, (y * 9) as u8, 190])
        }));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
            .unwrap();
        out
    }

    fn insert_after_soi(jpeg: &[u8], segment: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&jpeg[..2]);
        out.extend_from_slice(segment);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn strips_exif_xmp_iptc_and_comments() {
        let jpeg = sample_jpeg();
        let exif_data = b"Exif\0\0MM\0\x2a\0\0\0\x08GPS secret camera";
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((exif_data.len() + 2) as u16).to_be_bytes());
        app1.extend_from_slice(exif_data);
        let xmp_data = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>secret</x:xmpmeta>";
        let mut app1_xmp = vec![0xFF, 0xE1];
        app1_xmp.extend_from_slice(&((xmp_data.len() + 2) as u16).to_be_bytes());
        app1_xmp.extend_from_slice(xmp_data);
        let comment = b"secret comment";
        let mut com = vec![0xFF, 0xFE];
        com.extend_from_slice(&((comment.len() + 2) as u16).to_be_bytes());
        com.extend_from_slice(comment);
        let mut iptc = vec![0xFF, 0xED];
        iptc.extend_from_slice(&((10u16 + 2).to_be_bytes()));
        iptc.extend_from_slice(b"Photoshop\0");
        let mut jfif_thumb = vec![0xFF, 0xE0];
        let mut thumb_payload = b"JFIF\0".to_vec();
        thumb_payload.extend_from_slice(&[1, 1, 0, 0, 72, 0, 72, 1, 1]);
        thumb_payload.extend_from_slice(b"secretthumb");
        jfif_thumb.extend_from_slice(&((thumb_payload.len() + 2) as u16).to_be_bytes());
        jfif_thumb.extend_from_slice(&thumb_payload);

        let tainted = insert_after_soi(&jpeg, &jfif_thumb);
        let tainted = insert_after_soi(&tainted, &app1);
        let tainted = insert_after_soi(&tainted, &app1_xmp);
        let tainted = insert_after_soi(&tainted, &com);
        let tainted = insert_after_soi(&tainted, &iptc);

        let (clean, removed) = strip(&tainted).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(removed.iter().any(|x| x == "Comment"));
        assert!(removed.iter().any(|x| x == "JFIF header"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert!(clean.len() < tainted.len());
        let decoded = image::load_from_memory(&clean).unwrap();
        assert_eq!(decoded.width(), 32);
        assert_eq!(decoded.height(), 24);
        let again = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(decoded.to_rgb8().as_raw(), again.to_rgb8().as_raw());
    }

    #[test]
    fn keeps_orientation_without_personal_exif() {
        let jpeg = sample_jpeg();
        let mut tainted = insert_after_soi(&jpeg, &crate::strip::exif::jpeg_app1_segment(6));
        let comment = b"secret note";
        let mut com = vec![0xFF, 0xFE];
        com.extend_from_slice(&((comment.len() + 2) as u16).to_be_bytes());
        com.extend_from_slice(comment);
        tainted = insert_after_soi(&tainted, &com);

        let (clean, removed) = strip(&tainted).unwrap();
        assert!(removed.iter().any(|x| x == "EXIF"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert!(clean.len() < tainted.len());
        assert_eq!(crate::strip::exif::jpeg_orientation(&clean), Some(6));
        assert_eq!(&clean[2..4], &[0xFF, 0xE1]);
        let decoded = image::load_from_memory(&clean).unwrap();
        let again = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(decoded.to_rgb8().as_raw(), again.to_rgb8().as_raw());
    }

    #[test]
    fn strips_non_adobe_app14_and_keeps_adobe_app14() {
        let jpeg = sample_jpeg();
        let make_app14 = |payload: &[u8]| {
            let mut seg = vec![0xFF, 0xEE];
            seg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            seg.extend_from_slice(payload);
            seg
        };
        let tainted = insert_after_soi(&jpeg, &make_app14(b"VendorSecretData"));
        let (clean, removed) = strip(&tainted).unwrap();
        assert!(removed.iter().any(|x| x == "APP14 metadata"));
        assert!(!clean.windows(6).any(|w| w == b"Secret"));

        let with_adobe = insert_after_soi(&jpeg, &make_app14(b"Adobe\x00\x64secret"));
        let (clean, removed) = strip(&with_adobe).unwrap();
        assert!(!removed.iter().any(|x| x == "APP14 metadata"));
        assert!(clean.windows(5).any(|w| w == b"Adobe"));
    }

    #[test]
    fn strips_jfif_and_is_stable_on_second_pass() {
        let jpeg = sample_jpeg();
        let (clean, removed) = strip(&jpeg).unwrap();
        assert!(removed.iter().any(|x| x == "JFIF header"));
        let (again, more) = strip(&clean).unwrap();
        assert!(more.is_empty());
        assert_eq!(again, clean);
        let decoded = image::load_from_memory(&clean).unwrap();
        let original = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(decoded.to_rgb8().as_raw(), original.to_rgb8().as_raw());
    }
}
