use crate::dust::Dust;
use crate::preview::build_preview;
use crate::strip::{self, detect_format, is_supported_path, Format, StripReport};
use crate::theme;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontFamily,
    FontId, Frame, Label, Layout, Margin, Painter, Pos2, Rect, Response, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
const MARK_PNG: &[u8] = include_bytes!("../assets/mark.png");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
const UV_FULL: Rect = Rect {
    min: pos2(0.0, 0.0),
    max: pos2(1.0, 1.0),
};
const SUPPORTED_EXTS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "gif", "avif", "heic", "heif", "hif", "mp4",
    "m4v", "mov", "qt", "pdf",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Single,
    Bulk,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Secondary,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BulkStatus {
    Pending,
    Working,
    Done,
    Failed,
}

struct SingleFile {
    path: PathBuf,
    name: String,
    format: Format,
    size: u64,
    image_size: [usize; 2],
    texture: TextureHandle,
    outcome: Option<Result<StripReport, String>>,
    saved_to: Option<PathBuf>,
}

struct Thumb {
    handle: TextureHandle,
    size: [usize; 2],
}

struct BulkItem {
    path: PathBuf,
    name: String,
    format: Format,
    size: u64,
    thumb: Thumb,
    status: BulkStatus,
    report: Option<StripReport>,
    error: Option<String>,
    saved_to: Option<PathBuf>,
}

struct Worker {
    rx: Receiver<(usize, Result<StripReport, String>, PathBuf)>,
    expected: usize,
    received: usize,
}

struct BulkState {
    items: Vec<BulkItem>,
    output_dir: Option<PathBuf>,
    worker: Option<Worker>,
    running: bool,
}

struct Notice {
    text: String,
    at: f64,
    ok: bool,
}

pub struct ExifApp {
    mode: Mode,
    pending_mode: Option<Mode>,
    mark_tex: TextureHandle,
    logo_tex: TextureHandle,
    single: Option<SingleFile>,
    single_error: Option<String>,
    bulk: BulkState,
    preview_rect: Option<Rect>,
    bulk_rect: Option<Rect>,
    dust: Option<Dust>,
    texture_counter: u64,
    applied_scale: f32,
    auto_scale_frames: u32,
    notice: Option<Notice>,
    last_now: f64,
}

fn rgba_image(bytes: &[u8]) -> ColorImage {
    let img = image::load_from_memory(bytes)
        .unwrap_or_else(|_| image::DynamicImage::ImageRgba8(image::RgbaImage::new(4, 4)))
        .to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    ColorImage::from_rgba_unmultiplied([w, h], img.as_raw())
}

fn load_tex(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    ctx.load_texture(name, rgba_image(bytes), TextureOptions::LINEAR)
}

pub fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(ICON_PNG)
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(4, 4));
    egui::IconData {
        rgba: img.as_raw().clone(),
        width: img.width(),
        height: img.height(),
    }
}

impl ExifApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::configure_fonts(&cc.egui_ctx);
        theme::configure_style(&cc.egui_ctx);
        let mark_tex = load_tex(&cc.egui_ctx, "brand-mark", MARK_PNG);
        let logo_tex = load_tex(&cc.egui_ctx, "brand-logo", LOGO_PNG);
        Self {
            mode: Mode::Single,
            pending_mode: None,
            mark_tex,
            logo_tex,
            single: None,
            single_error: None,
            bulk: BulkState {
                items: Vec::new(),
                output_dir: None,
                worker: None,
                running: false,
            },
            preview_rect: None,
            bulk_rect: None,
            dust: None,
            texture_counter: 0,
            applied_scale: 0.0,
            auto_scale_frames: 0,
            notice: None,
            last_now: 0.0,
        }
    }

    fn now(&self, ctx: &egui::Context) -> f64 {
        ctx.input(|i| i.time)
    }

    fn set_notice(&mut self, text: impl Into<String>, ok: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            at: self.last_now,
            ok,
        });
    }

    fn next_tex_name(&mut self, prefix: &str) -> String {
        self.texture_counter += 1;
        format!("{prefix}-{}", self.texture_counter)
    }

    fn auto_scale(&mut self, ctx: &egui::Context) {
        let Some(size) = ctx.input(|i| i.viewport().monitor_size) else {
            return;
        };
        self.auto_scale_frames = self.auto_scale_frames.saturating_add(1);
        if self.applied_scale > 0.0 && self.auto_scale_frames % 45 != 0 {
            return;
        }
        let native = size * ctx.zoom_factor();
        let w = native.x.round().max(1.0) as u32;
        let h = native.y.round().max(1.0) as u32;
        let scale = theme::resolution_scale(w, h);
        if (scale - self.applied_scale).abs() > 0.01 {
            self.applied_scale = scale;
            ctx.set_zoom_factor(scale);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(
                theme::BASE_W,
                theme::BASE_H,
            )));
            ctx.request_repaint();
        }
    }

    fn open_single(&mut self, ctx: &egui::Context, path: PathBuf) {
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                self.single = None;
                self.single_error = Some(format!("Could not read that file: {e}"));
                return;
            }
        };
        let Some(format) = detect_format(Some(&path), &data) else {
            self.single = None;
            self.single_error = Some("That file type is not supported".into());
            return;
        };
        let prev = build_preview(format, &data);
        let image_size = [prev.image.width() as usize, prev.image.height() as usize];
        let color = ColorImage::from_rgba_unmultiplied(image_size, prev.image.as_raw());
        let name_tex = self.next_tex_name("preview");
        let texture = ctx.load_texture(name_tex, color, TextureOptions::LINEAR);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        self.single = Some(SingleFile {
            format,
            name,
            size: data.len() as u64,
            image_size,
            texture,
            outcome: None,
            saved_to: None,
            path,
        });
        self.single_error = None;
        self.dust = None;
    }

    fn add_bulk_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        if !path.is_file() || !is_supported_path(&path) {
            return;
        }
        if self.bulk.items.iter().any(|i| i.path == path) {
            return;
        }
        let Some(format) = detect_format(Some(&path), &[]) else {
            return;
        };
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let prev = if size <= 32 * 1024 * 1024 {
            match std::fs::read(&path) {
                Ok(bytes) => build_preview(format, &bytes),
                Err(_) => build_preview(format, &[]),
            }
        } else {
            build_preview(format, &[])
        };
        let image_size = [prev.image.width() as usize, prev.image.height() as usize];
        let color = ColorImage::from_rgba_unmultiplied(image_size, prev.image.as_raw());
        let name_tex = self.next_tex_name("thumb");
        let handle = ctx.load_texture(name_tex, color, TextureOptions::LINEAR);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        self.bulk.items.push(BulkItem {
            path,
            name,
            format,
            size,
            thumb: Thumb {
                handle,
                size: image_size,
            },
            status: BulkStatus::Pending,
            report: None,
            error: None,
            saved_to: None,
        });
    }

    fn add_bulk_files(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if self.bulk.running {
            return;
        }
        for p in paths {
            self.add_bulk_path(ctx, p);
        }
    }

    fn collect_folder(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                Self::collect_folder(&p, out);
            } else if is_supported_path(&p) {
                out.push(p);
            }
        }
    }

    fn add_folder(&mut self, ctx: &egui::Context, dir: PathBuf) {
        if self.bulk.running {
            return;
        }
        let mut found = Vec::new();
        Self::collect_folder(&dir, &mut found);
        let count = found.len();
        for p in found {
            self.add_bulk_path(ctx, p);
        }
        if count == 0 {
            self.set_notice("No supported files in that folder", false);
        } else if self.mode != Mode::Bulk {
            self.mode = Mode::Bulk;
        }
    }

    fn pick_single(&mut self, ctx: &egui::Context) {
        let dialog = rfd::FileDialog::new()
            .set_title("Choose a file to clean")
            .add_filter("Supported files", SUPPORTED_EXTS);
        if let Some(path) = dialog.pick_file() {
            self.open_single(ctx, path);
        }
    }

    fn pick_bulk_files(&mut self, ctx: &egui::Context) {
        let dialog = rfd::FileDialog::new()
            .set_title("Add files")
            .add_filter("Supported files", SUPPORTED_EXTS);
        if let Some(paths) = dialog.pick_files() {
            self.add_bulk_files(ctx, paths);
        }
    }

    fn pick_bulk_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Add a folder")
            .pick_folder()
        {
            self.add_folder(ctx, dir);
        }
    }

    fn run_single(&mut self, ctx: &egui::Context) {
        let Some(file) = &self.single else {
            return;
        };
        let name = file.name.clone();
        let input = file.path.clone();
        let dialog = rfd::FileDialog::new()
            .set_title("Save cleaned copy")
            .set_file_name(&format!("cleaned-{name}"));
        let Some(out) = dialog.save_file() else {
            return;
        };
        if same_path(&input, &out) {
            self.set_notice(
                "Choose a new name — the original is never overwritten",
                false,
            );
            return;
        }
        match strip::strip_file(&input, &out) {
            Ok(report) => {
                let removed = if report.removed.is_empty() {
                    "No hidden metadata found".to_string()
                } else {
                    format!("Removed: {}", report.removed.join(", "))
                };
                self.set_notice(format!("{} · saved as {}", removed, file_label(&out)), true);
                if let Some(file) = &mut self.single {
                    file.outcome = Some(Ok(report));
                    file.saved_to = Some(out);
                }
                let now = self.now(ctx);
                let tex = self
                    .single
                    .as_ref()
                    .map(|f| f.texture.id())
                    .unwrap_or(self.mark_tex.id());
                let rect = self.preview_rect.unwrap_or_else(|| {
                    Rect::from_center_size(ctx.content_rect().center(), vec2(320.0, 330.0))
                });
                self.dust = Some(Dust::new(tex, rect, now));
                ctx.request_repaint();
            }
            Err(err) => {
                self.set_notice("Could not clean that file", false);
                if let Some(file) = &mut self.single {
                    file.outcome = Some(Err(err));
                    file.saved_to = Some(out);
                }
            }
        }
    }

    fn start_bulk(&mut self, ctx: &egui::Context) {
        if self.bulk.running || self.bulk.items.is_empty() {
            return;
        }
        let pending = self
            .bulk
            .items
            .iter()
            .filter(|i| i.status != BulkStatus::Done)
            .count();
        if pending == 0 {
            self.set_notice("Everything in the list is already cleaned", true);
            return;
        }
        let out_dir = if let Some(dir) = self.bulk.output_dir.clone() {
            dir
        } else {
            match rfd::FileDialog::new()
                .set_title("Choose output folder")
                .pick_folder()
            {
                Some(dir) => {
                    let exists = std::fs::metadata(&dir).map(|m| m.is_dir()).unwrap_or(false);
                    if !exists && std::fs::create_dir_all(&dir).is_err() {
                        self.set_notice("Could not use that output folder", false);
                        return;
                    }
                    self.bulk.output_dir = Some(dir.clone());
                    dir
                }
                None => return,
            }
        };
        let (tx, rx) = mpsc::channel();
        let mut expected = 0usize;
        for (i, item) in self.bulk.items.iter_mut().enumerate() {
            if item.status == BulkStatus::Done {
                continue;
            }
            item.status = BulkStatus::Working;
            item.report = None;
            item.error = None;
            item.saved_to = None;
            expected += 1;
            let input = item.path.clone();
            let target = unique_destination(&out_dir, &input);
            let sender = tx.clone();
            std::thread::spawn(move || {
                let res = strip::strip_file(&input, &target);
                let _ = sender.send((i, res, target));
            });
        }
        drop(tx);
        self.bulk.running = true;
        self.bulk.worker = Some(Worker {
            rx,
            expected,
            received: 0,
        });
        self.dust = None;
        ctx.request_repaint();
    }

    fn poll_bulk(&mut self, ctx: &egui::Context) {
        let mut messages = Vec::new();
        let mut finished = false;
        if let Some(worker) = &mut self.bulk.worker {
            loop {
                match worker.rx.try_recv() {
                    Ok(msg) => {
                        worker.received += 1;
                        messages.push(msg);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if worker.received >= worker.expected {
                finished = true;
            }
        }
        for (idx, res, target) in messages {
            if let Some(item) = self.bulk.items.get_mut(idx) {
                match res {
                    Ok(report) => {
                        item.status = BulkStatus::Done;
                        item.report = Some(report);
                        item.saved_to = Some(target);
                        item.error = None;
                    }
                    Err(err) => {
                        item.status = BulkStatus::Failed;
                        item.error = Some(err);
                    }
                }
            }
        }
        if finished {
            let failed = self
                .bulk
                .items
                .iter()
                .filter(|i| i.status == BulkStatus::Failed)
                .count();
            let done = self
                .bulk
                .items
                .iter()
                .filter(|i| i.status == BulkStatus::Done)
                .count();
            if failed == 0 {
                self.set_notice(
                    format!("Cleaned {} file{}", done, if done == 1 { "" } else { "s" }),
                    true,
                );
            } else {
                self.set_notice(format!("Cleaned {} · {} failed", done, failed), false);
            }
            if done > 0 {
                let rect = self.bulk_rect.unwrap_or_else(|| {
                    Rect::from_center_size(ctx.content_rect().center(), vec2(320.0, 260.0))
                });
                self.dust = Some(Dust::new(self.mark_tex.id(), rect, self.now(ctx)));
                ctx.request_repaint();
            }
            self.bulk.worker = None;
            self.bulk.running = false;
        }
        if self.bulk.running {
            ctx.request_repaint_after(Duration::from_millis(90));
        }
    }

    fn handle_drop(&mut self, ctx: &egui::Context, dropped: Vec<PathBuf>) {
        let mut files = Vec::new();
        let mut folders = Vec::new();
        for p in dropped {
            if p.is_dir() {
                folders.push(p);
            } else if p.is_file() && is_supported_path(&p) {
                files.push(p);
            }
        }
        if files.is_empty() && folders.is_empty() {
            self.set_notice("That file type is not supported", false);
            return;
        }
        if files.len() == 1 && folders.is_empty() {
            self.open_single(ctx, files.remove(0));
            return;
        }
        self.mode = Mode::Bulk;
        for p in files {
            self.add_bulk_path(ctx, p);
        }
        for d in folders {
            let mut found = Vec::new();
            Self::collect_folder(&d, &mut found);
            for p in found {
                self.add_bulk_path(ctx, p);
            }
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.dust = None;
        self.single_error = None;
    }

    fn header(&mut self, ui: &mut Ui) {
        let mut clicked: Option<Mode> = None;
        egui::Panel::top("header")
            .exact_size(64.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter().hline(
                    full.x_range(),
                    full.max.y - 0.5,
                    Stroke::new(1.0, theme::BORDER_DIM),
                );
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    let (mark_rect, _) = ui.allocate_exact_size(vec2(52.0, 30.0), Sense::hover());
                    ui.painter()
                        .image(self.mark_tex.id(), mark_rect, UV_FULL, Color32::WHITE);
                    ui.label(
                        RichText::new("EXIF Data Remover")
                            .font(FontId::new(14.0, FontFamily::Proportional))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if text_tab(ui, "Bulk", self.mode == Mode::Bulk).clicked() {
                            clicked = Some(Mode::Bulk);
                        }
                        if text_tab(ui, "Single", self.mode == Mode::Single).clicked() {
                            clicked = Some(Mode::Single);
                        }
                    });
                });
            });
        if let Some(m) = clicked {
            self.pending_mode = Some(m);
        }
    }

    fn draw_single(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.single.is_none() {
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            let mut browse = false;
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::top_down(Align::Center)),
                |ui| {
                    ui.add_space(28.0);
                    let logo_size = vec2(276.0, 184.0);
                    ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(self.logo_tex.id(), logo_size)),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("Drop a file here to remove its metadata")
                            .font(FontId::new(15.0, FontFamily::Proportional))
                            .color(theme::TEXT),
                    );
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new("JPEG, PNG, WebP, GIF, AVIF, HEIC, PDF, MP4 and MOV — nothing leaves this computer")
                            .font(FontId::new(11.0, FontFamily::Proportional))
                            .color(theme::MUTED),
                    );
                    ui.add_space(16.0);
                    if allocate_button(ui, "Choose file", 132.0, 38.0, Btn::Primary, true).clicked() {
                        browse = true;
                    }
                    if let Some(err) = &self.single_error {
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(err)
                                .font(FontId::new(11.0, FontFamily::Proportional))
                                .color(theme::ERROR),
                        );
                    }
                },
            );
            if browse {
                self.pick_single(&ctx);
            }
            return;
        }

        let file = self.single.as_ref().unwrap();
        let tex = file.texture.clone();
        let img_size = file.image_size;
        let fmt = file.format;
        let name = file.name.clone();
        let folder = file
            .path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let size = file.size;
        let outcome = file.outcome.clone();
        let saved_to = file.saved_to.clone();

        let total = ui.available_size();
        let gap = 18.0;
        let left_w = (total.x * 0.55).round().clamp(280.0, 372.0);
        let right_w = (total.x - left_w - gap).max(180.0);
        let mut choose = false;
        let mut delete = false;
        let mut preview_bounds = None;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let (preview, preview_resp) =
                ui.allocate_exact_size(vec2(left_w, total.y), Sense::hover());
            let p = ui.painter_at(preview);
            p.rect_filled(preview, CornerRadius::same(theme::R_CARD), theme::FIELD);
            p.rect_stroke(
                preview,
                CornerRadius::same(theme::R_CARD),
                Stroke::new(
                    1.0,
                    if preview_resp.hovered() {
                        theme::BORDER
                    } else {
                        theme::BORDER_DIM
                    },
                ),
                StrokeKind::Inside,
            );
            let inner = preview.shrink(10.0);
            let tv = vec2(img_size[0] as f32, img_size[1] as f32);
            let sc = (inner.width() / tv.x)
                .min(inner.height() / tv.y)
                .min(6.0)
                .max(0.01);
            let img_rect = Rect::from_center_size(inner.center(), tv * sc);
            p.image(tex.id(), img_rect, UV_FULL, Color32::WHITE);
            preview_bounds = Some(preview);

            ui.allocate_ui_with_layout(
                vec2(right_w, total.y),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(right_w);
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{}  ·  {}", fmt.label(), human_bytes(size)))
                            .font(FontId::new(10.8, FontFamily::Proportional))
                            .color(theme::MUTED),
                    );
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(
                            RichText::new(&name)
                                .font(FontId::new(15.0, FontFamily::Proportional))
                                .color(theme::TEXT),
                        )
                        .wrap(),
                    );
                    ui.add_space(3.0);
                    let short_folder = shorten_px(&format!("in {}", folder), right_w, 11.0);
                    ui.add(
                        Label::new(
                            RichText::new(short_folder)
                                .font(FontId::new(11.0, FontFamily::Proportional))
                                .color(theme::MUTED),
                        )
                        .truncate(),
                    );
                    ui.add_space(20.0);
                    if allocate_button(ui, "Delete metadata", right_w, 40.0, Btn::Primary, true)
                        .clicked()
                    {
                        delete = true;
                    }
                    ui.add_space(8.0);
                    if allocate_button(
                        ui,
                        "Choose another file",
                        right_w,
                        34.0,
                        Btn::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        choose = true;
                    }
                    ui.add_space(18.0);
                    let status_rect = ui.available_rect_before_wrap();
                    let sp = ui.painter_at(status_rect);
                    paint_single_status(&sp, status_rect, right_w, &outcome, saved_to.as_deref());
                },
            );
        });
        if preview_bounds.is_some() {
            self.preview_rect = preview_bounds;
        }
        if choose {
            self.pick_single(&ctx);
        }
        if delete {
            self.run_single(&ctx);
        }
    }

    fn draw_bulk(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.bulk.items.is_empty() {
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            let mut add_files = false;
            let mut add_folder = false;
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::top_down(Align::Center)),
                |ui| {
                    ui.add_space(28.0);
                    let logo_size = vec2(276.0, 184.0);
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(
                        self.logo_tex.id(),
                        logo_size,
                    )));
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("Drop files or a whole folder here")
                            .font(FontId::new(15.0, FontFamily::Proportional))
                            .color(theme::TEXT),
                    );
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new("Every file is cleaned into the output folder you choose")
                            .font(FontId::new(11.0, FontFamily::Proportional))
                            .color(theme::MUTED),
                    );
                    ui.add_space(16.0);
                    ui.allocate_ui_with_layout(
                        vec2(244.0, 38.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if allocate_button(ui, "Add files", 118.0, 38.0, Btn::Primary, true)
                                .clicked()
                            {
                                add_files = true;
                            }
                            if allocate_button(ui, "Add folder", 118.0, 38.0, Btn::Secondary, true)
                                .clicked()
                            {
                                add_folder = true;
                            }
                        },
                    );
                },
            );
            if add_files {
                self.pick_bulk_files(&ctx);
            }
            if add_folder {
                self.pick_bulk_folder(&ctx);
            }
            return;
        }

        let running = self.bulk.running;
        let total_w = ui.available_width();
        let avail_h = ui.available_height();
        let total_size: u64 = self.bulk.items.iter().map(|i| i.size).sum();
        let count = self.bulk.items.len();
        let mut add_files = false;
        let mut add_folder = false;
        let mut clear = false;
        let mut choose_output = false;
        let mut start_delete = false;

        let (top_rect, _) = ui.allocate_exact_size(vec2(total_w, 28.0), Sense::hover());
        let tp = ui.painter_at(top_rect);
        tp.text(
            pos2(top_rect.min.x + 2.0, top_rect.center().y),
            Align2::LEFT_CENTER,
            format!(
                "{} file{}  ·  {}",
                count,
                if count == 1 { "" } else { "s" },
                human_bytes(total_size)
            ),
            FontId::new(11.2, FontFamily::Proportional),
            theme::MUTED,
        );
        let clear_rect = Rect::from_min_size(
            pos2(top_rect.max.x - 48.0, top_rect.min.y + 1.0),
            vec2(48.0, 26.0),
        );
        let folder_rect = Rect::from_min_size(
            pos2(clear_rect.min.x - 86.0, top_rect.min.y + 1.0),
            vec2(82.0, 26.0),
        );
        let files_rect = Rect::from_min_size(
            pos2(folder_rect.min.x - 66.0, top_rect.min.y + 1.0),
            vec2(62.0, 26.0),
        );
        if button_at(ui, clear_rect, "Clear", Btn::Text, !running).clicked() && !running {
            clear = true;
        }
        if button_at(ui, folder_rect, "Add folder", Btn::Text, !running).clicked() && !running {
            add_folder = true;
        }
        if button_at(ui, files_rect, "Add files", Btn::Text, !running).clicked() && !running {
            add_files = true;
        }

        ui.add_space(8.0);
        let list_h = (avail_h - 28.0 - 8.0 - 12.0 - 40.0).max(80.0);
        let mut remove_idx: Option<usize> = None;
        let mut retry_idx: Option<usize> = None;
        let mut list_rect = None;

        ScrollArea::vertical()
            .id_salt("bulk-list")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let start = ui.cursor().min;
                let width = ui.available_width();
                for (i, item) in self.bulk.items.iter().enumerate() {
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(vec2(width, 52.0), Sense::hover());
                    let p = ui.painter_at(row_rect);
                    if row_resp.hovered() {
                        p.rect_filled(row_rect, CornerRadius::same(theme::R_CONTROL), theme::PANEL);
                    }
                    p.hline(
                        row_rect.x_range(),
                        row_rect.max.y - 0.5,
                        Stroke::new(1.0, theme::BORDER_DIM),
                    );

                    let thumb_box = Rect::from_min_size(
                        pos2(row_rect.min.x + 6.0, row_rect.center().y - 18.0),
                        vec2(58.0, 36.0),
                    );
                    p.rect_filled(thumb_box, CornerRadius::same(theme::R_SMALL), theme::FIELD);
                    let inner = thumb_box.shrink(2.0);
                    let tw = item.thumb.size[0] as f32;
                    let th = item.thumb.size[1] as f32;
                    let sc = (inner.width() / tw).min(inner.height() / th).max(0.01);
                    let tr = Rect::from_center_size(inner.center(), vec2(tw * sc, th * sc));
                    p.image(item.thumb.handle.id(), tr, UV_FULL, Color32::WHITE);

                    let remove_rect = Rect::from_center_size(
                        pos2(row_rect.max.x - 17.0, row_rect.center().y),
                        vec2(26.0, 26.0),
                    );
                    let remove_resp = ui.interact(
                        remove_rect,
                        ui.scope_id().with(("bulk-remove", i)),
                        if running {
                            Sense::hover()
                        } else {
                            Sense::click()
                        },
                    );
                    let remove_hover = !running && remove_resp.hovered();
                    if remove_hover {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        p.rect_filled(
                            remove_rect,
                            CornerRadius::same(theme::R_CONTROL),
                            theme::PANEL_HI,
                        );
                    }
                    p.text(
                        remove_rect.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        FontId::new(14.0, FontFamily::Proportional),
                        if !running && remove_resp.hovered() {
                            theme::TEXT
                        } else {
                            theme::DIM
                        },
                    );
                    if !running && remove_resp.clicked() {
                        remove_idx = Some(i);
                    }

                    let right_x = remove_rect.min.x - 8.0;
                    let mut status_reserved = 62.0;
                    match item.status {
                        BulkStatus::Pending => {
                            p.text(
                                pos2(right_x, row_rect.center().y),
                                Align2::RIGHT_CENTER,
                                "Ready",
                                FontId::new(11.0, FontFamily::Proportional),
                                theme::MUTED,
                            );
                        }
                        BulkStatus::Working => {
                            status_reserved = 70.0;
                            p.text(
                                pos2(right_x, row_rect.center().y),
                                Align2::RIGHT_CENTER,
                                "Cleaning",
                                FontId::new(11.0, FontFamily::Proportional),
                                theme::ACCENT,
                            );
                        }
                        BulkStatus::Done => {
                            p.text(
                                pos2(right_x, row_rect.center().y),
                                Align2::RIGHT_CENTER,
                                "Cleaned",
                                FontId::new(11.0, FontFamily::Proportional),
                                theme::TEXT_DIM,
                            );
                        }
                        BulkStatus::Failed => {
                            let retry_rect = Rect::from_center_size(
                                pos2(right_x - 26.0, row_rect.center().y),
                                vec2(52.0, 26.0),
                            );
                            let resp = ui.interact(
                                retry_rect,
                                ui.scope_id().with(("bulk-retry", i)),
                                if running {
                                    Sense::hover()
                                } else {
                                    Sense::click()
                                },
                            );
                            paint_button(
                                &p,
                                retry_rect,
                                "Retry",
                                Btn::Secondary,
                                !running,
                                !running && resp.hovered(),
                                !running && resp.is_pointer_button_down_on(),
                            );
                            if !running && resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if !running && resp.clicked() {
                                retry_idx = Some(i);
                            }
                        }
                    }

                    let tx = thumb_box.max.x + 12.0;
                    let text_w = (right_x - status_reserved - tx).max(40.0);
                    p.text(
                        pos2(tx, row_rect.min.y + 16.5),
                        Align2::LEFT_CENTER,
                        shorten_px(&item.name, text_w, 12.5),
                        FontId::new(12.5, FontFamily::Proportional),
                        theme::TEXT,
                    );
                    let second_y = row_rect.min.y + 35.0;
                    match item.status {
                        BulkStatus::Pending => {
                            let text = format!(
                                "{}  ·  {}",
                                item.format.short_label(),
                                human_bytes(item.size)
                            );
                            p.text(
                                pos2(tx, second_y),
                                Align2::LEFT_CENTER,
                                shorten_px(&text, text_w, 10.6),
                                FontId::new(10.6, FontFamily::Proportional),
                                theme::MUTED,
                            );
                        }
                        BulkStatus::Working => {
                            let text = format!("Removing metadata  ·  {}", human_bytes(item.size));
                            p.text(
                                pos2(tx, second_y),
                                Align2::LEFT_CENTER,
                                shorten_px(&text, text_w, 10.6),
                                FontId::new(10.6, FontFamily::Proportional),
                                theme::TEXT_DIM,
                            );
                        }
                        BulkStatus::Done => {
                            let text = match &item.report {
                                Some(r) if !r.removed.is_empty() => format!(
                                    "{} → {}  ·  Removed: {}",
                                    human_bytes(r.before as u64),
                                    human_bytes(r.after as u64),
                                    r.removed.join(", ")
                                ),
                                Some(r) => format!(
                                    "{} → {}  ·  No hidden metadata found",
                                    human_bytes(r.before as u64),
                                    human_bytes(r.after as u64)
                                ),
                                None => String::new(),
                            };
                            p.text(
                                pos2(tx, second_y),
                                Align2::LEFT_CENTER,
                                shorten_px(&text, text_w, 10.6),
                                FontId::new(10.6, FontFamily::Proportional),
                                theme::MUTED,
                            );
                        }
                        BulkStatus::Failed => {
                            let text = item
                                .error
                                .clone()
                                .unwrap_or_else(|| "Could not clean this file".into());
                            p.text(
                                pos2(tx, second_y),
                                Align2::LEFT_CENTER,
                                shorten_px(&text, text_w, 10.6),
                                FontId::new(10.6, FontFamily::Proportional),
                                theme::ERROR,
                            );
                        }
                    }
                }
                let _ = start;
                list_rect = Some(Rect::from_min_max(
                    pos2(
                        ui.max_rect().min.x,
                        ui.cursor().min.y - (self.bulk.items.len() as f32 * 54.0).min(list_h),
                    ),
                    pos2(ui.max_rect().max.x, ui.cursor().min.y),
                ));
            });
        if let Some(r) = list_rect {
            self.bulk_rect = Some(r);
        }

        ui.add_space(12.0);
        let (bot_rect, _) = ui.allocate_exact_size(
            vec2(total_w, (avail_h - 28.0 - 8.0 - list_h - 12.0).max(40.0)),
            Sense::hover(),
        );
        let bp = ui.painter_at(bot_rect);
        let del_rect = Rect::from_min_size(
            pos2(bot_rect.max.x - 154.0, bot_rect.center().y - 19.0),
            vec2(154.0, 38.0),
        );
        let out_w = 126.0;
        let out_rect = Rect::from_min_size(
            pos2(del_rect.min.x - 8.0 - out_w, bot_rect.center().y - 17.0),
            vec2(out_w, 34.0),
        );
        let folder_text = match &self.bulk.output_dir {
            Some(d) => format!("Saves to  {}", d.display()),
            None => "Output folder is asked when you start".to_string(),
        };
        let path_w = (out_rect.min.x - bot_rect.min.x - 16.0).max(40.0);
        bp.text(
            pos2(bot_rect.min.x + 2.0, bot_rect.center().y),
            Align2::LEFT_CENTER,
            shorten_px(&folder_text, path_w, 10.8),
            FontId::new(10.8, FontFamily::Proportional),
            if self.bulk.output_dir.is_some() {
                theme::MUTED
            } else {
                theme::DIM
            },
        );
        let out_label = if self.bulk.output_dir.is_some() {
            "Change output"
        } else {
            "Choose output"
        };
        if button_at(ui, out_rect, out_label, Btn::Secondary, !running).clicked() && !running {
            choose_output = true;
        }
        let del_label = if running {
            "Cleaning…"
        } else {
            "Delete metadata"
        };
        if button_at(ui, del_rect, del_label, Btn::Primary, !running).clicked() && !running {
            start_delete = true;
        }

        if let Some(idx) = remove_idx {
            if idx < self.bulk.items.len() && !self.bulk.running {
                let removed = self.bulk.items.remove(idx);
                self.set_notice(format!("Removed {} from the list", removed.name), true);
            }
        }
        if let Some(idx) = retry_idx {
            if !self.bulk.running {
                if let Some(it) = self.bulk.items.get_mut(idx) {
                    it.status = BulkStatus::Pending;
                    it.error = None;
                    it.report = None;
                    it.saved_to = None;
                }
            }
        }
        if clear && !self.bulk.running {
            self.bulk.items.clear();
            self.set_notice("List cleared", true);
        }
        if add_files {
            self.pick_bulk_files(&ctx);
        }
        if add_folder {
            self.pick_bulk_folder(&ctx);
        }
        if choose_output {
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("Choose output folder")
                .pick_folder()
            {
                self.bulk.output_dir = Some(dir);
            }
        }
        if start_delete {
            self.start_bulk(&ctx);
        }
    }
}

impl eframe::App for ExifApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        let now = self.now(ctx);
        self.last_now = now;
        self.auto_scale(ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.handle_drop(ctx, dropped);
        }
        let drop_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());

        self.poll_bulk(ctx);

        if let Some(d) = &self.dust {
            if d.is_finished(now) {
                self.dust = None;
            }
        }

        self.header(ui);
        if let Some(m) = self.pending_mode.take() {
            self.set_mode(m);
        }

        if let Some(n) = &self.notice {
            if now - n.at > 5.5 {
                self.notice = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }

        egui::CentralPanel::default_margins()
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(20, 18)),
            )
            .show(ui, |ui| match self.mode {
                Mode::Single => self.draw_single(ui),
                Mode::Bulk => self.draw_bulk(ui),
            });

        let full = ctx.content_rect();
        let dust_alive = match &self.dust {
            Some(d) => d.draw(ctx, now, full),
            None => false,
        };
        if !dust_alive {
            self.dust = None;
        } else {
            ctx.request_repaint();
        }

        if let Some(n) = &self.notice {
            paint_notice(ctx, full, n);
            ctx.request_repaint_after(Duration::from_millis(300));
        }

        if drop_hover {
            paint_drop_overlay(ctx, full, self.mode, self.single.is_some());
        }
    }
}

fn text_tab(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(54.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let p = ui.painter_at(rect);
    let color = if selected {
        theme::TEXT
    } else if hovered {
        theme::TEXT_DIM
    } else {
        theme::MUTED
    };
    if hovered && !selected {
        p.rect_filled(
            rect.shrink2(vec2(2.0, 4.0)),
            CornerRadius::same(theme::R_CONTROL),
            theme::PANEL,
        );
    }
    p.text(
        pos2(rect.center().x, rect.center().y - 1.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        color,
    );
    if selected {
        let bar = Rect::from_min_size(
            pos2(rect.min.x + 12.0, rect.max.y - 5.0),
            vec2(rect.width() - 24.0, 2.0),
        );
        p.rect_filled(bar, CornerRadius::same(theme::R_LINE), theme::ACCENT);
    }
    resp
}

fn paint_button(
    p: &Painter,
    rect: Rect,
    label: &str,
    kind: Btn,
    enabled: bool,
    hovered: bool,
    down: bool,
) {
    let radius = CornerRadius::same(theme::R_CONTROL);
    let (fill, stroke, fg) = if !enabled {
        match kind {
            Btn::Primary => (theme::PANEL, Color32::TRANSPARENT, theme::DIM),
            Btn::Secondary => (theme::PANEL, theme::BORDER_DIM, theme::DIM),
            Btn::Text => (Color32::TRANSPARENT, Color32::TRANSPARENT, theme::DIM),
        }
    } else {
        match kind {
            Btn::Primary => {
                if down {
                    (theme::ACCENT_DARK, theme::ACCENT_DARK, Color32::WHITE)
                } else if hovered {
                    (theme::ACCENT_HOVER, theme::ACCENT_HOVER, Color32::WHITE)
                } else {
                    (theme::ACCENT, theme::ACCENT, Color32::WHITE)
                }
            }
            Btn::Secondary => {
                if down {
                    (theme::ACCENT_DARK, theme::ACCENT, theme::TEXT)
                } else if hovered {
                    (theme::PANEL_HI, theme::BORDER, theme::TEXT)
                } else {
                    (theme::PANEL, theme::BORDER, theme::TEXT)
                }
            }
            Btn::Text => {
                if down {
                    (theme::PANEL_HI, Color32::TRANSPARENT, theme::TEXT)
                } else if hovered {
                    (theme::PANEL, Color32::TRANSPARENT, theme::TEXT)
                } else {
                    (Color32::TRANSPARENT, Color32::TRANSPARENT, theme::MUTED)
                }
            }
        }
    };
    if fill != Color32::TRANSPARENT {
        p.rect_filled(rect, radius, fill);
    }
    if stroke != Color32::TRANSPARENT {
        p.rect_stroke(rect, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        fg,
    );
}

fn allocate_button(
    ui: &mut Ui,
    label: &str,
    width: f32,
    height: f32,
    kind: Btn,
    enabled: bool,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), sense);
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_button(
        &ui.painter_at(rect),
        rect,
        label,
        kind,
        enabled,
        hovered,
        enabled && resp.is_pointer_button_down_on(),
    );
    resp
}

fn button_at(ui: &mut Ui, rect: Rect, label: &str, kind: Btn, enabled: bool) -> Response {
    let id = ui
        .scope_id()
        .with(("button", label, rect.min.x.to_bits(), rect.min.y.to_bits()));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.interact(rect, id, sense);
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_button(
        &ui.painter_at(rect),
        rect,
        label,
        kind,
        enabled,
        hovered,
        enabled && resp.is_pointer_button_down_on(),
    );
    resp
}

fn paint_wrapped(
    p: &Painter,
    top_left: Pos2,
    width: f32,
    text: &str,
    size: f32,
    color: Color32,
    line_height: f32,
) -> f32 {
    let mut job = egui::text::LayoutJob::default();
    job.wrap = egui::text::TextWrapping::wrap_at_width(width.max(20.0));
    job.halign = Align::LEFT;
    job.append(
        text,
        0.0,
        egui::text::TextFormat {
            font_id: FontId::new(size, FontFamily::Proportional),
            color,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    let galley = p.layout_job(job);
    let h = galley.size().y;
    p.galley(top_left, galley, color);
    h
}

fn paint_single_status(
    p: &Painter,
    rect: Rect,
    width: f32,
    outcome: &Option<Result<StripReport, String>>,
    saved_to: Option<&Path>,
) {
    let x = rect.min.x;
    let y = rect.min.y;
    let bottom = rect.max.y;
    match outcome {
        None => {
            let mut cy = y;
            p.text(
                pos2(x, cy),
                Align2::LEFT_TOP,
                "Ready",
                FontId::new(12.5, FontFamily::Proportional),
                theme::TEXT,
            );
            cy += 22.0;
            let h = paint_wrapped(
                p,
                pos2(x, cy),
                width,
                "EXIF, GPS, XMP, comments, timestamps, AI content credentials and author details are wiped from the copy you save.",
                11.2,
                theme::MUTED,
                16.5,
            );
            cy += h + 10.0;
            if cy + 14.0 <= bottom {
                paint_wrapped(
                    p,
                    pos2(x, cy),
                    width,
                    "The original file is never modified.",
                    11.2,
                    theme::DIM,
                    16.5,
                );
            }
        }
        Some(Ok(report)) => {
            let cy0 = y + 1.0;
            p.circle_filled(pos2(x + 7.0, cy0 + 7.5), 7.0, theme::ACCENT);
            p.line_segment(
                [pos2(x + 3.4, cy0 + 7.5), pos2(x + 6.0, cy0 + 10.2)],
                Stroke::new(1.5, Color32::WHITE),
            );
            p.line_segment(
                [pos2(x + 6.0, cy0 + 10.2), pos2(x + 10.6, cy0 + 4.6)],
                Stroke::new(1.5, Color32::WHITE),
            );
            p.text(
                pos2(x + 21.0, cy0),
                Align2::LEFT_TOP,
                "Cleaned",
                FontId::new(12.5, FontFamily::Proportional),
                theme::TEXT,
            );
            let after = report.after as i64;
            let before = report.before as i64;
            let delta = after - before;
            let summary = if delta < 0 {
                format!(
                    "{} → {}  ·  {} smaller",
                    human_bytes(before as u64),
                    human_bytes(after as u64),
                    human_bytes((-delta) as u64)
                )
            } else if delta > 0 {
                format!(
                    "{} → {}  ·  {} larger",
                    human_bytes(before as u64),
                    human_bytes(after as u64),
                    human_bytes(delta as u64)
                )
            } else {
                format!("{}  ·  same size", human_bytes(after as u64))
            };
            let mut cy = cy0 + 26.0;
            let text = if report.removed.is_empty() {
                "No hidden metadata was found in this file.".to_string()
            } else {
                format!("Removed: {}", report.removed.join(", "))
            };
            let h = paint_wrapped(p, pos2(x, cy), width, &text, 11.2, theme::MUTED, 16.5);
            cy += h + 8.0;
            if let Some(s) = saved_to {
                let path_line = format!("Saved to  {}", s.display());
                if cy + 14.0 <= bottom - 18.0 {
                    let short = shorten_px(&path_line, width, 10.5);
                    p.text(
                        pos2(x, cy),
                        Align2::LEFT_TOP,
                        short,
                        FontId::new(10.5, FontFamily::Proportional),
                        theme::TEXT_DIM,
                    );
                    cy += 16.0;
                }
            }
            if cy + 12.0 <= bottom {
                p.text(
                    pos2(x, cy),
                    Align2::LEFT_TOP,
                    summary,
                    FontId::new(10.5, FontFamily::Proportional),
                    theme::DIM,
                );
            }
        }
        Some(Err(err)) => {
            let cy0 = y + 1.0;
            p.circle_stroke(
                pos2(x + 7.0, cy0 + 7.5),
                7.0,
                Stroke::new(1.5, theme::ERROR),
            );
            p.line_segment(
                [pos2(x + 4.0, cy0 + 4.5), pos2(x + 10.0, cy0 + 10.5)],
                Stroke::new(1.5, theme::ERROR),
            );
            p.line_segment(
                [pos2(x + 10.0, cy0 + 4.5), pos2(x + 4.0, cy0 + 10.5)],
                Stroke::new(1.5, theme::ERROR),
            );
            p.text(
                pos2(x + 21.0, cy0),
                Align2::LEFT_TOP,
                "Could not clean this file",
                FontId::new(12.5, FontFamily::Proportional),
                theme::ERROR,
            );
            let cy = cy0 + 26.0;
            paint_wrapped(p, pos2(x, cy), width, err, 11.2, theme::MUTED, 16.5);
            if cy + 54.0 <= bottom {
                p.text(
                    pos2(x, bottom - 14.0),
                    Align2::LEFT_TOP,
                    "Nothing was written.",
                    FontId::new(10.5, FontFamily::Proportional),
                    theme::DIM,
                );
            }
        }
    }
}

fn paint_notice(ctx: &egui::Context, full: Rect, n: &Notice) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("notice"),
    ));
    let text = shorten_px(&n.text, (full.width() - 88.0).max(120.0), 11.5);
    let galley = painter.layout_no_wrap(
        text,
        FontId::new(11.5, FontFamily::Proportional),
        theme::TEXT,
    );
    let gs = galley.size();
    let rect = Rect::from_center_size(
        pos2(full.center().x, full.max.y - 17.0),
        vec2(gs.x + 44.0, 28.0),
    );
    painter.rect_filled(rect, CornerRadius::same(theme::R_CONTROL), theme::PANEL);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::R_CONTROL),
        Stroke::new(
            1.0,
            if n.ok {
                theme::BORDER
            } else {
                theme::ACCENT_DARK
            },
        ),
        StrokeKind::Inside,
    );
    let dot = pos2(rect.min.x + 15.0, rect.center().y);
    painter.circle_filled(
        dot,
        if n.ok { 3.0 } else { 3.5 },
        if n.ok { theme::TEXT_DIM } else { theme::ACCENT },
    );
    painter.galley(
        pos2(rect.min.x + 27.0, rect.center().y - gs.y / 2.0),
        galley,
        theme::TEXT,
    );
}

fn paint_drop_overlay(ctx: &egui::Context, full: Rect, mode: Mode, has_single: bool) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("drop-overlay"),
    ));
    p.rect_filled(
        full,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(10, 10, 12, 228),
    );
    let inner = full.shrink(16.0);
    p.rect_stroke(
        inner,
        CornerRadius::same(theme::R_CARD),
        Stroke::new(1.2, theme::ACCENT),
        StrokeKind::Inside,
    );
    let label = if mode == Mode::Single && !has_single {
        "Drop a file to clean"
    } else if mode == Mode::Bulk {
        "Drop files or folders"
    } else {
        "Drop to clean"
    };
    p.text(
        full.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(15.0, FontFamily::Proportional),
        theme::TEXT,
    );
}

fn shorten_middle(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let keep_front = (max_chars - 1) * 3 / 5;
    let keep_back = max_chars - 1 - keep_front;
    let front: String = s.chars().take(keep_front).collect();
    let back: String = s.chars().skip(count - keep_back).collect();
    format!("{}…{}", front, back)
}

fn shorten_px(s: &str, avail_px: f32, font_size: f32) -> String {
    let count = s.chars().count();
    let max_chars = ((avail_px / (font_size * 0.62)).floor() as usize).max(4);
    if count <= max_chars {
        return s.to_string();
    }
    shorten_middle(s, max_chars)
}

fn human_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "copy".into())
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn unique_destination(out_dir: &Path, input: &Path) -> PathBuf {
    let name = input
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "file".into());
    let mut cand = out_dir.join(&name);
    if cand == input || cand.exists() {
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        let ext = input.extension().map(|e| e.to_string_lossy().to_string());
        for n in 1..10_000u32 {
            let suffix = if n == 1 {
                "cleaned".to_string()
            } else {
                format!("cleaned-{}", n)
            };
            let fname = match &ext {
                Some(e) => format!("{}-{}.{}", stem, suffix, e),
                None => format!("{}-{}", stem, suffix),
            };
            cand = out_dir.join(fname);
            if !cand.exists() && cand != input {
                break;
            }
        }
    }
    cand
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_long_names_in_the_middle() {
        assert_eq!(shorten_middle("short.txt", 20), "short.txt");
        assert_eq!(shorten_middle("abcdefghij", 5), "ab…ij");
        assert!(shorten_middle("a-very-long-file-name-for-testing.jpeg", 12).contains('…'));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(2048), "2.0 KB");
        assert_eq!(human_bytes(1024 * 1024 * 3), "3.0 MB");
    }

    #[test]
    fn unique_destination_never_overwrites_existing_or_input() {
        let dir = std::env::temp_dir().join(format!("exif-remover-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("photo.jpg");
        std::fs::write(&input, b"x").unwrap();
        let dest = unique_destination(&dir, &input);
        assert_ne!(dest, input);
        assert_eq!(dest.file_name().unwrap(), "photo-cleaned.jpg");
        std::fs::write(&dest, b"y").unwrap();
        let dest2 = unique_destination(&dir, &input);
        assert_eq!(dest2.file_name().unwrap(), "photo-cleaned-2.jpg");
        let other = dir.join("out");
        std::fs::create_dir_all(&other).unwrap();
        assert_eq!(unique_destination(&other, &input), other.join("photo.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_path_detects_identical_inputs() {
        let dir = std::env::temp_dir().join(format!("exif-remover-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"x").unwrap();
        assert!(same_path(&a, &a));
        assert!(!same_path(&a, &b));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
