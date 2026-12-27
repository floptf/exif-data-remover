use super::push_unique;

fn skip_subblocks(data: &[u8], mut pos: usize) -> Result<usize, String> {
    loop {
        if pos >= data.len() {
            return Err("Truncated GIF sub-block".into());
        }
        let len = data[pos] as usize;
        pos += 1;
        if len == 0 {
            return Ok(pos);
        }
        if pos + len > data.len() {
            return Err("Truncated GIF sub-block payload".into());
        }
        pos += len;
    }
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    if data.len() < 13 || !(data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        return Err("Invalid GIF signature".into());
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..6]);
    out.extend_from_slice(&data[6..13]);
    let packed = data[10];
    let mut i = 13usize;
    if packed & 0x80 != 0 {
        let gct_len = 3 * (1usize << ((packed & 0x07) + 1));
        if i + gct_len > data.len() {
            return Err("Truncated GIF color table".into());
        }
        out.extend_from_slice(&data[i..i + gct_len]);
        i += gct_len;
    }
    let mut removed = Vec::new();
    let mut saw_trailer = false;

    while i < data.len() {
        let block = data[i];
        if block == 0x3B {
            out.push(0x3B);
            saw_trailer = true;
            break;
        }
        if block == 0x21 {
            if i + 2 > data.len() {
                return Err("Truncated GIF extension".into());
            }
            let label = data[i + 1];
            let end = skip_subblocks(data, i + 2)?;
            let mut keep = true;
            match label {
                0xF9 => {}
                0x01 => {
                    keep = false;
                    push_unique(&mut removed, "Plain text extension");
                }
                0xFE => {
                    keep = false;
                    push_unique(&mut removed, "Comment");
                }
                0xFF => {
                    if i + 14 <= data.len() {
                        let app_id = &data[i + 3..i + 14];
                        if app_id.starts_with(b"NETSCAPE2.0") || app_id.starts_with(b"ANIMEXTS1.0")
                        {
                            keep = true;
                        } else if app_id.starts_with(b"XMP DataXMP") {
                            keep = false;
                            push_unique(&mut removed, "XMP");
                        } else {
                            keep = false;
                            push_unique(&mut removed, "Application extension");
                        }
                    } else {
                        keep = false;
                        push_unique(&mut removed, "Application extension");
                    }
                }
                _ => {
                    keep = false;
                    push_unique(&mut removed, "Extension metadata");
                }
            }
            if keep {
                out.extend_from_slice(&data[i..end]);
            }
            i = end;
            continue;
        }
        if block == 0x2C {
            if i + 10 > data.len() {
                return Err("Truncated GIF image descriptor".into());
            }
            let img_packed = data[i + 9];
            let mut pos = i + 10;
            if img_packed & 0x80 != 0 {
                let lct_len = 3 * (1usize << ((img_packed & 0x07) + 1));
                pos += lct_len;
            }
            if pos >= data.len() {
                return Err("Truncated GIF image data".into());
            }
            pos += 1;
            let end = skip_subblocks(data, pos)?;
            out.extend_from_slice(&data[i..end]);
            i = end;
            continue;
        }
        return Err("Unexpected GIF block".into());
    }
    if !saw_trailer {
        return Err("Incomplete GIF file".into());
    }
    Ok((out, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{AnimationDecoder, Frame, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn sample_gif() -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = GifEncoder::new(&mut out);
        for frame_i in 0..2u32 {
            let img = RgbaImage::from_fn(16, 16, |x, y| {
                Rgba([(x * 9 + frame_i * 30) as u8, (y * 12) as u8, 200, 255])
            });
            encoder.encode_frame(Frame::new(img)).unwrap();
        }
        drop(encoder);
        out
    }

    #[test]
    fn strips_comment_application_and_plain_text_extensions() {
        let gif = sample_gif();
        let pos = gif.len() - 1;
        let mut comment = vec![0x21, 0xFE, 5];
        comment.extend_from_slice(b"hello");
        comment.push(0);
        let xmp_payload = b"<x:xmpmeta>secret</x:xmpmeta>";
        let mut app = vec![0x21, 0xFF, 11];
        app.extend_from_slice(b"XMP DataXMP");
        app.push(xmp_payload.len() as u8);
        app.extend_from_slice(xmp_payload);
        app.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&gif[..pos]);
        out.extend_from_slice(&comment);
        out.extend_from_slice(&app);
        out.extend_from_slice(&gif[pos..]);

        let (clean, removed) = strip(&out).unwrap();
        assert!(removed.iter().any(|x| x == "Comment"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(!clean.windows(5).any(|w| w == b"hello"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        let mut decoded = image::load_from_memory_with_format(&clean, ImageFormat::Gif).unwrap();
        let _ = &mut decoded;
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(&clean)).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert!(clean.windows(4).any(|w| w == b"GIF8"));
    }

    #[test]
    fn keeps_clean_gif_identical() {
        let gif = sample_gif();
        let (clean, removed) = strip(&gif).unwrap();
        assert!(removed.is_empty());
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(&clean)).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
    }
}
