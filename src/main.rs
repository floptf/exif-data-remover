#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
pub use exif_data_remover::{preview, strip};

mod app;
mod dust;
mod theme;

use app::ExifApp;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("EXIF Data Remover")
            .with_app_id("exif-data-remover")
            .with_inner_size([theme::BASE_W, theme::BASE_H])
            .with_min_inner_size([theme::MIN_W, theme::MIN_H])
            .with_resizable(true)
            .with_maximize_button(false)
            .with_icon(app::window_icon()),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "EXIF Data Remover",
        options,
        Box::new(|cc| Ok(Box::new(ExifApp::new(cc)))),
    )
}
