pub(crate) mod exif;
mod gif;
mod heif;
mod jpeg;
mod pdf;
mod png;
mod video;
mod webp;

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Gif,
    Avif,
    Heif,
    Mp4,
    Mov,
    Pdf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Video,
    Document,
}

#[derive(Clone, Debug)]
pub struct StripOutput {
    pub format: Format,
    pub data: Vec<u8>,
    pub removed: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct StripReport {
    pub format: Format,
    pub removed: Vec<String>,
    pub before: usize,
    pub after: usize,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => "WEBP",
            Format::Gif => "GIF",
            Format::Avif => "AVIF",
            Format::Heif => "HEIF",
            Format::Mp4 => "MP4",
            Format::Mov => "MOV",
            Format::Pdf => "PDF",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Format::Jpeg => "JPG",
            Format::Png => "PNG",
            Format::WebP => "WEBP",
            Format::Gif => "GIF",
            Format::Avif => "AVIF",
            Format::Heif => "HEIC",
            Format::Mp4 => "MP4",
            Format::Mov => "MOV",
            Format::Pdf => "PDF",
        }
    }

    pub fn kind(self) -> FileKind {
        match self {
            Format::Jpeg
            | Format::Png
            | Format::WebP
            | Format::Gif
            | Format::Avif
            | Format::Heif => FileKind::Image,
            Format::Mp4 | Format::Mov => FileKind::Video,
            Format::Pdf => FileKind::Document,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::WebP => "webp",
            Format::Gif => "gif",
            Format::Avif => "avif",
            Format::Heif => "heic",
            Format::Mp4 => "mp4",
            Format::Mov => "mov",
            Format::Pdf => "pdf",
        }
    }
}

pub fn detect_format(path: Option<&Path>, data: &[u8]) -> Option<Format> {
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return Some(Format::Jpeg);
    }
    if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(Format::Png);
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some(Format::WebP);
    }
    if data.len() >= 6 && (data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        return Some(Format::Gif);
    }
    if data.len() >= 5 && data.starts_with(b"%PDF-") {
        return Some(Format::Pdf);
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let brand = &data[8..12];
        let ext = path
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        let is_avif_brand = brand == b"avif" || brand == b"avis";
        let is_heif_brand = matches!(
            brand,
            b"heic"
                | b"heix"
                | b"hevc"
                | b"hevx"
                | b"heim"
                | b"heis"
                | b"hevm"
                | b"hevs"
                | b"mif1"
                | b"msf1"
        );
        let ext_avif = matches!(ext.as_deref(), Some("avif"));
        let ext_heif = matches!(ext.as_deref(), Some("heic" | "heif" | "hif"));
        let ext_mov = matches!(ext.as_deref(), Some("mov" | "qt"));
        if ext_avif || is_avif_brand {
            return Some(Format::Avif);
        }
        if ext_heif || is_heif_brand {
            return Some(Format::Heif);
        }
        if ext_mov || brand == b"qt  " {
            return Some(Format::Mov);
        }
        return Some(Format::Mp4);
    }
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => Some(Format::Jpeg),
        "png" => Some(Format::Png),
        "webp" => Some(Format::WebP),
        "gif" => Some(Format::Gif),
        "avif" => Some(Format::Avif),
        "heic" | "heif" | "hif" => Some(Format::Heif),
        "mp4" | "m4v" => Some(Format::Mp4),
        "mov" | "qt" => Some(Format::Mov),
        "pdf" => Some(Format::Pdf),
        _ => None,
    }
}

pub fn is_supported_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg"
                    | "jpeg"
                    | "jpe"
                    | "jfif"
                    | "png"
                    | "webp"
                    | "gif"
                    | "avif"
                    | "heic"
                    | "heif"
                    | "hif"
                    | "mp4"
                    | "m4v"
                    | "mov"
                    | "qt"
                    | "pdf"
            )
        })
        .unwrap_or(false)
}

fn push_unique(list: &mut Vec<String>, label: impl Into<String>) {
    let label = label.into();
    if !label.is_empty() && !list.iter().any(|x| x == &label) {
        list.push(label);
    }
}

pub fn strip_bytes(path: Option<&Path>, data: &[u8]) -> Result<StripOutput, String> {
    let format = detect_format(path, data).ok_or_else(|| "Unsupported file format".to_string())?;
    let (out, mut removed) = match format {
        Format::Jpeg => jpeg::strip(data)?,
        Format::Png => png::strip(data)?,
        Format::WebP => webp::strip(data)?,
        Format::Gif => gif::strip(data)?,
        Format::Avif | Format::Heif => heif::strip(data)?,
        Format::Mp4 | Format::Mov => video::strip(data)?,
        Format::Pdf => pdf::strip(data)?,
    };
    let mut clean = Vec::new();
    for item in removed.drain(..) {
        push_unique(&mut clean, item);
    }
    Ok(StripOutput {
        format,
        data: out,
        removed: clean,
    })
}

pub fn strip_file(input: &Path, output: &Path) -> Result<StripReport, String> {
    let data = std::fs::read(input).map_err(|e| format!("Cannot read file: {e}"))?;
    let result = strip_bytes(Some(input), &data)?;
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create folder: {e}"))?;
        }
    }
    std::fs::write(output, &result.data).map_err(|e| format!("Cannot write file: {e}"))?;
    Ok(StripReport {
        format: result.format,
        removed: result.removed,
        before: data.len(),
        after: result.data.len(),
    })
}
