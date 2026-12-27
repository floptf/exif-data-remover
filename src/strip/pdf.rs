use super::push_unique;
use lopdf::{Dictionary, Document, Object, ObjectId};

fn is_dct_stream(dict: &Dictionary) -> bool {
    match dict.get(b"Filter") {
        Ok(Object::Name(name)) => name == b"DCTDecode",
        Ok(Object::Array(items)) => {
            items.len() == 1
                && items[0]
                    .as_name()
                    .map(|name| name == b"DCTDecode")
                    .unwrap_or(false)
        }
        _ => false,
    }
}

fn clean_embedded_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[0..2]);
    let mut changed = false;
    let mut i = 2usize;
    while i < data.len() {
        if data[i] != 0xFF {
            return None;
        }
        let start = i;
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            return None;
        }
        let marker = data[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            out.extend_from_slice(&data[start..]);
            return if changed { Some(out) } else { None };
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            out.extend_from_slice(&data[start..i]);
            continue;
        }
        if i + 2 > data.len() {
            return None;
        }
        let len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if len < 2 || i + len > data.len() {
            return None;
        }
        let seg_end = i + len;
        let payload = &data[i + 2..seg_end];
        let keep = match marker {
            0xE0 => payload.starts_with(b"JFIF\0"),
            0xE2 => payload.starts_with(b"ICC_PROFILE\0"),
            0xEE => payload.starts_with(b"Adobe"),
            0xE1 | 0xE3..=0xED | 0xEF | 0xFE => false,
            _ => true,
        };
        if keep {
            out.extend_from_slice(&data[start..seg_end]);
        } else {
            changed = true;
        }
        i = seg_end;
    }
    None
}

fn info_label(key: &[u8]) -> &'static str {
    match key {
        b"Author" => "Author",
        b"Creator" => "Creator",
        b"Producer" => "Producer",
        b"CreationDate" | b"ModDate" => "Timestamps",
        b"Title" => "Title",
        b"Subject" => "Subject",
        b"Keywords" => "Keywords",
        b"Trapped" => "PDF info",
        _ => "Custom info",
    }
}

pub fn strip(data: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut doc = Document::load_mem(data).map_err(|e| format!("Cannot parse PDF: {e}"))?;
    let mut removed = Vec::new();

    let info = doc.trailer.get(b"Info").ok().cloned();
    if let Some(obj) = info {
        match obj {
            Object::Reference(id) => {
                if let Some(Object::Dictionary(dict)) = doc.objects.get_mut(&id) {
                    let keys: Vec<Vec<u8>> = dict.iter().map(|(k, _)| k.clone()).collect();
                    for key in &keys {
                        push_unique(&mut removed, info_label(key));
                        dict.remove(key);
                    }
                }
                doc.delete_object(id);
            }
            Object::Dictionary(dict) => {
                let keys: Vec<Vec<u8>> = dict.iter().map(|(k, _)| k.clone()).collect();
                for key in keys {
                    push_unique(&mut removed, info_label(&key));
                }
            }
            _ => {}
        }
        doc.trailer.remove(b"Info");
    }

    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    let mut metadata_targets: Vec<ObjectId> = Vec::new();
    for id in ids {
        let mut found = None;
        let mut is_metadata_object = false;
        if let Some(obj) = doc.objects.get_mut(&id) {
            match obj {
                Object::Dictionary(dict) => {
                    found = dict.remove(b"Metadata");
                    if dict.remove(b"PieceInfo").is_some() {
                        push_unique(&mut removed, "PDF private data");
                    }
                    is_metadata_object = dict
                        .get(b"Type")
                        .ok()
                        .and_then(|o| o.as_name().ok())
                        .map(|n| n == b"Metadata")
                        .unwrap_or(false);
                }
                Object::Stream(stream) => {
                    found = stream.dict.remove(b"Metadata");
                    if stream.dict.remove(b"PieceInfo").is_some() {
                        push_unique(&mut removed, "PDF private data");
                    }
                    is_metadata_object = stream
                        .dict
                        .get(b"Type")
                        .ok()
                        .and_then(|o| o.as_name().ok())
                        .map(|n| n == b"Metadata")
                        .unwrap_or(false);
                    if is_dct_stream(&stream.dict) {
                        if let Some(clean) = clean_embedded_jpeg(&stream.content) {
                            stream.set_content(clean);
                            push_unique(&mut removed, "Embedded image metadata");
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(target) = found {
            push_unique(&mut removed, "XMP");
            match target {
                Object::Reference(mid) => metadata_targets.push(mid),
                _ => {}
            }
        }
        if is_metadata_object {
            metadata_targets.push(id);
            push_unique(&mut removed, "XMP");
        }
    }
    for id in metadata_targets {
        doc.delete_object(id);
    }
    if doc.trailer.remove(b"ID").is_some() {
        push_unique(&mut removed, "Document ID");
    }

    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| format!("Cannot write PDF: {e}"))?;
    Ok((out, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    fn sample_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let root_id = doc.new_object_id();
        let info_id = doc.new_object_id();
        let xmp_id = doc.new_object_id();
        let pages_id = doc.new_object_id();
        doc.objects.insert(
            root_id,
            Object::Dictionary(dictionary! {
                "Type" => "Catalog",
                "Pages" => Object::Reference(pages_id),
                "Metadata" => Object::Reference(xmp_id),
            }),
        );
        doc.objects.insert(
            info_id,
            Object::Dictionary(dictionary! {
                "Author" => Object::string_literal("Jane Secret"),
                "Producer" => Object::string_literal("PrivateTool 1.0"),
                "CreationDate" => Object::string_literal("D:20240101120000Z"),
                "Keywords" => Object::string_literal("top-secret"),
            }),
        );
        doc.objects.insert(
            xmp_id,
            Object::Stream(Stream::new(
                dictionary! {
                    "Type" => "Metadata",
                    "Subtype" => "XML",
                },
                b"<x:xmpmeta>creator-secret-xmp</x:xmpmeta>".to_vec(),
            )),
        );
        doc.trailer.set("Root", Object::Reference(root_id));
        doc.trailer.set("Info", Object::Reference(info_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn removes_info_and_xmp() {
        let pdf = sample_pdf();
        let (clean, removed) = strip(&pdf).unwrap();
        assert!(removed.iter().any(|x| x == "Author"));
        assert!(removed.iter().any(|x| x == "Producer"));
        assert!(removed.iter().any(|x| x == "Timestamps"));
        assert!(removed.iter().any(|x| x == "XMP"));
        assert!(!clean.windows(10).any(|w| w == b"Jane Secret"));
        assert!(!clean.windows(8).any(|w| w == b"PrivateT"));
        assert!(!clean.windows(12).any(|w| w == b"xmpmeta"));
        let reloaded = Document::load_mem(&clean).unwrap();
        assert!(reloaded.trailer.get(b"Info").is_err());
        assert!(!reloaded.objects.keys().any(|id| {
            reloaded
                .objects
                .get(id)
                .map(|o| match o {
                    Object::Stream(s) => {
                        s.dict.get(b"Type").ok().and_then(|x| x.as_name().ok())
                            == Some(b"Metadata".as_slice())
                    }
                    _ => false,
                })
                .unwrap_or(false)
        }));
    }

    #[test]
    fn strips_metadata_from_embedded_jpeg_streams() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 16, |x, y| {
            image::Rgb([(x * 9) as u8, (y * 7) as u8, 80])
        }));
        let mut jpeg = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        let payload = b"JP\x00\x00secretjumb";
        let mut app11 = vec![0xFF, 0xEB];
        app11.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        app11.extend_from_slice(payload);
        let mut tainted_jpeg = Vec::new();
        tainted_jpeg.extend_from_slice(&jpeg[..2]);
        tainted_jpeg.extend_from_slice(&app11);
        tainted_jpeg.extend_from_slice(&jpeg[2..]);

        let mut doc = Document::with_version("1.7");
        let root_id = doc.new_object_id();
        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let image_id = doc.new_object_id();
        doc.objects.insert(
            root_id,
            Object::Dictionary(dictionary! {
                "Type" => "Catalog",
                "Pages" => Object::Reference(pages_id),
            }),
        );
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        doc.objects.insert(
            page_id,
            Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(pages_id),
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            }),
        );
        doc.objects.insert(
            image_id,
            Object::Stream(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => 16,
                    "Height" => 16,
                    "ColorSpace" => "DeviceRGB",
                    "BitsPerComponent" => 8,
                    "Filter" => "DCTDecode",
                },
                tainted_jpeg.clone(),
            )),
        );
        doc.trailer.set("Root", Object::Reference(root_id));
        let mut pdf = Vec::new();
        doc.save_to(&mut pdf).unwrap();

        let (clean, removed) = strip(&pdf).unwrap();
        assert!(removed.iter().any(|x| x == "Embedded image metadata"));
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        let reloaded = Document::load_mem(&clean).unwrap();
        let stream = reloaded
            .objects
            .values()
            .find_map(|o| match o {
                Object::Stream(s) => {
                    let subtype = s
                        .dict
                        .get(b"Subtype")
                        .ok()
                        .and_then(|x| x.as_name().ok())
                        .unwrap_or(b"");
                    if subtype == b"Image" {
                        Some(s)
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(stream.content.len(), jpeg.len());
        let cleaned_img = image::load_from_memory(&stream.content).unwrap();
        let original_img = image::load_from_memory(&tainted_jpeg).unwrap();
        assert_eq!(
            cleaned_img.to_rgb8().as_raw(),
            original_img.to_rgb8().as_raw()
        );
    }
}
