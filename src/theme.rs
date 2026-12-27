use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};
use std::sync::Arc;

pub const BASE_W: f32 = 660.0;
pub const BASE_H: f32 = 444.0;
pub const MIN_W: f32 = 600.0;
pub const MIN_H: f32 = 420.0;

pub const BG: Color32 = Color32::from_rgb(13, 13, 15);
pub const PANEL: Color32 = Color32::from_rgb(20, 20, 23);
pub const PANEL_HI: Color32 = Color32::from_rgb(29, 29, 33);
pub const FIELD: Color32 = Color32::from_rgb(8, 8, 10);
pub const BORDER: Color32 = Color32::from_rgb(44, 44, 50);
pub const BORDER_DIM: Color32 = Color32::from_rgb(31, 31, 36);
pub const TEXT: Color32 = Color32::from_rgb(240, 239, 236);
pub const TEXT_DIM: Color32 = Color32::from_rgb(180, 178, 174);
pub const MUTED: Color32 = Color32::from_rgb(124, 122, 128);
pub const DIM: Color32 = Color32::from_rgb(88, 86, 92);
pub const ACCENT: Color32 = Color32::from_rgb(240, 66, 58);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(255, 92, 82);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(150, 42, 38);
pub const ERROR: Color32 = Color32::from_rgb(246, 120, 112);

pub const R_CARD: u8 = 10;
pub const R_CONTROL: u8 = 6;
pub const R_SMALL: u8 = 4;
pub const R_LINE: u8 = 1;

const RES_SCALES: &[(u32, u32, f32)] = &[
    (640, 480, 0.86),
    (800, 600, 0.90),
    (1024, 768, 0.96),
    (1152, 864, 0.98),
    (1280, 720, 0.98),
    (1280, 768, 0.98),
    (1280, 800, 0.98),
    (1280, 1024, 1.00),
    (1360, 768, 1.00),
    (1366, 768, 1.00),
    (1400, 900, 1.02),
    (1440, 900, 1.02),
    (1536, 864, 1.04),
    (1600, 900, 1.06),
    (1600, 1200, 1.10),
    (1680, 1050, 1.08),
    (1920, 1080, 1.12),
    (1920, 1200, 1.16),
    (2048, 1152, 1.18),
    (2048, 1536, 1.24),
    (2160, 1440, 1.28),
    (2304, 1440, 1.28),
    (2560, 1080, 1.20),
    (2560, 1440, 1.30),
    (2560, 1600, 1.34),
    (2880, 1620, 1.36),
    (2880, 1800, 1.38),
    (3200, 1800, 1.40),
    (3440, 1440, 1.38),
    (3456, 2234, 1.58),
    (3840, 1600, 1.45),
    (3840, 2160, 1.62),
    (3840, 2400, 1.68),
    (4096, 2160, 1.66),
    (5120, 1440, 1.48),
    (5120, 2160, 1.74),
    (5120, 2880, 1.82),
    (6016, 3384, 1.92),
    (6144, 3456, 1.94),
    (7680, 4320, 2.00),
];

pub fn resolution_scale(width: u32, height: u32) -> f32 {
    let (w, h) = if height > width {
        (height, width)
    } else {
        (width, height)
    };
    for &(tw, th, scale) in RES_SCALES {
        if tw == w && th == h {
            return scale;
        }
    }
    match h {
        0..=600 => 0.88,
        601..=720 => 0.98,
        721..=800 => 1.00,
        801..=900 => 1.02,
        901..=1050 => 1.08,
        1051..=1100 => 1.12,
        1101..=1250 => 1.16,
        1251..=1400 => 1.28,
        1401..=1500 => 1.31,
        1501..=1650 => 1.35,
        1651..=1850 => 1.38,
        1851..=2000 => 1.42,
        2001..=2250 => 1.60,
        2251..=2500 => 1.66,
        2501..=2900 => 1.82,
        2901..=3500 => 1.94,
        _ => 2.00,
    }
}

fn read_font(paths: &[&str]) -> Option<Vec<u8>> {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = read_font(&[
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        r"C:\Windows\Fonts\lucon.ttf",
    ]) {
        fonts.font_data.insert(
            "cascadia-mono".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = fonts.families.entry(family).or_default();
            list.insert(0, "cascadia-mono".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn configure_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(17.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
            (
                TextStyle::Monospace,
                FontId::new(11.5, FontFamily::Monospace),
            ),
            (
                TextStyle::Button,
                FontId::new(12.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(10.5, FontFamily::Proportional),
            ),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.window_margin = egui::Margin::same(0);
        style.spacing.menu_margin = egui::Margin::same(8);
        style.spacing.scroll.bar_width = 4.0;
        style.spacing.scroll.floating = false;
        style.animation_time = 0.12;
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(TEXT);
        visuals.panel_fill = BG;
        visuals.window_fill = BG;
        visuals.extreme_bg_color = FIELD;
        visuals.faint_bg_color = PANEL;
        visuals.selection.bg_fill = ACCENT_DARK;
        visuals.selection.stroke = Stroke::new(1.0, TEXT);
        visuals.hyperlink_color = ACCENT;
        visuals.widgets.noninteractive.bg_fill = PANEL;
        visuals.widgets.noninteractive.weak_bg_fill = PANEL;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_DIM);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.widgets.inactive.bg_fill = PANEL_HI;
        visuals.widgets.inactive.weak_bg_fill = PANEL_HI;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 40, 45);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(40, 40, 45);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(72, 72, 80));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.widgets.active.bg_fill = ACCENT_DARK;
        visuals.widgets.active.weak_bg_fill = ACCENT_DARK;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.widgets.open.bg_fill = PANEL_HI;
        visuals.widgets.open.weak_bg_fill = PANEL_HI;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
        visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.window_stroke = Stroke::new(1.0, BORDER);
        style.visuals = visuals;
    });
    ctx.tessellation_options_mut(|o| {
        o.feathering = true;
        o.feathering_size_in_pixels = 1.0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_resolutions_are_covered() {
        assert_eq!(resolution_scale(1366, 768), 1.0);
        assert!(resolution_scale(1920, 1080) > 1.0);
        assert!(resolution_scale(2560, 1440) > resolution_scale(1920, 1080));
        assert!(resolution_scale(3840, 2160) > resolution_scale(2560, 1440));
        assert_eq!(resolution_scale(768, 1366), 1.0);
        assert!(resolution_scale(1600, 900) >= 1.0);
    }
}
