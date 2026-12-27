use crate::strip::{FileKind, Format};
use image::{imageops::FilterType, Rgba, RgbaImage};

const MAX_W: u32 = 960;
const MAX_H: u32 = 680;

pub struct PreviewImage {
    pub image: RgbaImage,
    pub decoded: bool,
}

pub fn build_preview(format: Format, data: &[u8]) -> PreviewImage {
    match format {
        Format::Jpeg | Format::Png | Format::WebP | Format::Gif => {
            if let Ok(mut img) = image::load_from_memory(data) {
                if let Some(o) = crate::strip::exif::orientation_for(format, data) {
                    if let Some(orientation) = image::metadata::Orientation::from_exif(o as u8) {
                        img.apply_orientation(orientation);
                    }
                }
                let rgba = img.to_rgba8();
                let (w, h) = (rgba.width(), rgba.height());
                if w > 0 && h > 0 {
                    let scale = (MAX_W as f32 / w as f32)
                        .min(MAX_H as f32 / h as f32)
                        .min(1.0);
                    let nw = ((w as f32 * scale).round() as u32).max(1);
                    let nh = ((h as f32 * scale).round() as u32).max(1);
                    let resized = if nw != w || nh != h {
                        image::imageops::resize(&rgba, nw, nh, FilterType::Triangle)
                    } else {
                        rgba
                    };
                    return PreviewImage {
                        image: resized,
                        decoded: true,
                    };
                }
            }
            PreviewImage {
                image: placeholder(format),
                decoded: false,
            }
        }
        _ => PreviewImage {
            image: placeholder(format),
            decoded: false,
        },
    }
}

fn hash(x: u32, y: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn blend_px(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>, alpha: f32) {
    if x < 0 || y < 0 || x as u32 >= img.width() || y as u32 >= img.height() {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let a = alpha.clamp(0.0, 1.0);
    for c in 0..3 {
        p[c] = (p[c] as f32 * (1.0 - a) + color[c] as f32 * a) as u8;
    }
    p[3] = 255;
}

fn draw_line(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    color: Rgba<u8>,
    alpha: f32,
) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs()) * 2.0).ceil().max(1.0) as i32;
    let half = width / 2.0;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = x0 + (x1 - x0) * t;
        let py = y0 + (y1 - y0) * t;
        let r = half.ceil() as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                let fx = px + dx as f32;
                let fy = py + dy as f32;
                let d = ((fx - px).powi(2) + (fy - py).powi(2)).sqrt();
                if d <= half + 0.5 {
                    blend_px(img, fx.round() as i32, fy.round() as i32, color, alpha);
                }
            }
        }
    }
}

fn placeholder(format: Format) -> RgbaImage {
    let w = 480u32;
    let h = 300u32;
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            let base = 7.0 + 10.0 * (1.0 - fy) + 4.0 * fx;
            let mut r = base as u8;
            let mut g = base as u8;
            let mut b = (base + 1.0) as u8;
            let dx = fx - 0.82;
            let dy = fy - 0.86;
            let glow = (-(dx * dx * 6.0 + dy * dy * 7.0)).exp();
            r = r.saturating_add((glow * 95.0) as u8);
            g = g.saturating_add((glow * 8.0) as u8);
            b = b.saturating_add((glow * 10.0) as u8);
            let n = hash(x / 2, y / 2) & 0x0F;
            let noise = (n as i16 - 7) as i16 / 3;
            r = (r as i16 + noise).clamp(0, 255) as u8;
            g = (g as i16 + noise).clamp(0, 255) as u8;
            b = (b as i16 + noise).clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    let line_gray = Rgba([214, 214, 220, 255]);
    let dim_gray = Rgba([88, 88, 96, 255]);
    let red = Rgba([255, 43, 43, 255]);
    let kind = format.kind();
    let font_ext = format.short_label();
    match kind {
        FileKind::Image => {
            draw_line(&mut img, 150.0, 196.0, 190.0, 142.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 190.0, 142.0, 224.0, 178.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 224.0, 178.0, 252.0, 150.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 252.0, 150.0, 292.0, 196.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 150.0, 196.0, 292.0, 196.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 150.0, 196.0, 150.0, 108.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 150.0, 108.0, 242.0, 108.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 242.0, 108.0, 292.0, 158.0, 4.0, line_gray, 0.95);
            draw_line(&mut img, 292.0, 158.0, 292.0, 196.0, 4.0, line_gray, 0.95);
            for y in 0..24 {
                for x in 0..24 {
                    let dx = 232.0 - (x as f32);
                    let dy = 132.0 - (y as f32);
                    if dx * dx + dy * dy <= 10.0 * 10.0 {
                        blend_px(&mut img, 232 - x, 132 - y, red, 0.9);
                    }
                }
            }
        }
        FileKind::Video => {
            draw_line(&mut img, 152.0, 112.0, 290.0, 112.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 290.0, 112.0, 290.0, 194.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 290.0, 194.0, 152.0, 194.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 152.0, 194.0, 152.0, 112.0, 5.0, line_gray, 0.95);
            for i in 0..30 {
                let t = i as f32 / 29.0;
                let y = 122.0 + t * 60.0;
                let half = (1.0 - (t * 2.0 - 1.0).abs()) * 19.0;
                draw_line(&mut img, 212.0 - half, y, 212.0 + half, y, 2.0, red, 0.95);
            }
        }
        FileKind::Document => {
            draw_line(&mut img, 172.0, 108.0, 282.0, 108.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 282.0, 108.0, 308.0, 134.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 308.0, 134.0, 308.0, 196.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 308.0, 196.0, 172.0, 196.0, 5.0, line_gray, 0.95);
            draw_line(&mut img, 172.0, 196.0, 172.0, 108.0, 5.0, line_gray, 0.95);
            for i in 0..4 {
                let y = 140.0 + i as f32 * 13.0;
                draw_line(
                    &mut img,
                    190.0,
                    y,
                    if i == 3 { 260.0 } else { 286.0 },
                    y,
                    3.0,
                    if i == 1 { red } else { dim_gray },
                    0.95,
                );
            }
        }
    }
    let _ = font_ext;
    img
}
