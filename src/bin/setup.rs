#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, CornerRadius, FontFamily, FontId, Frame, Margin,
    Painter, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions,
};
use exif_data_remover::theme;
use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

const APP_NAME: &str = "EXIF Data Remover";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MARK_PNG: &[u8] = include_bytes!("../../assets/mark.png");
const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BASE_W: f32 = 600.0;
const BASE_H: f32 = 400.0;
const GREEN: Color32 = Color32::from_rgb(46, 184, 92);
const GREEN_DARK: Color32 = Color32::from_rgb(26, 112, 56);

fn local_appdata() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
}

fn install_dir() -> PathBuf {
    local_appdata().join("Programs").join(APP_NAME)
}

fn app_exe() -> PathBuf {
    install_dir().join("exif-data-remover.exe")
}

fn uninstall_exe() -> PathBuf {
    install_dir().join("uninstall.exe")
}

fn reg_key() -> String {
    format!(
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        APP_NAME
    )
}

fn hidden(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

fn reg_add(args: &[&str]) -> Result<(), String> {
    let status = hidden("reg")
        .args(["add", &reg_key()])
        .args(args)
        .arg("/f")
        .status()
        .map_err(|e| format!("Cannot update Windows settings: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Cannot update Windows settings".into())
    }
}

fn reg_delete() {
    let _ = hidden("reg").args(["delete", &reg_key(), "/f"]).status();
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

enum Payload {
    File(PathBuf),
    Bytes(Vec<u8>),
}

const PAYLOAD_MAGIC: &[u8; 8] = b"EXIFSET1";

fn embedded_payload(exe: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(exe).ok()?;
    if bytes.len() < 16 || &bytes[bytes.len() - 8..] != PAYLOAD_MAGIC {
        return None;
    }
    let len_bytes: [u8; 8] = bytes[bytes.len() - 16..bytes.len() - 8].try_into().ok()?;
    let len = u64::from_le_bytes(len_bytes) as usize;
    if len == 0 || len > bytes.len() - 16 {
        return None;
    }
    let start = bytes.len() - 16 - len;
    if &bytes[start..start + 2] != b"MZ" {
        return None;
    }
    Some(bytes[start..start + len].to_vec())
}

fn copy_without_payload(from: &Path, to: &Path) -> Result<(), String> {
    if let Ok(bytes) = fs::read(from) {
        if bytes.len() >= 16 && &bytes[bytes.len() - 8..] == PAYLOAD_MAGIC {
            let mut len_bytes = [0u8; 8];
            len_bytes.copy_from_slice(&bytes[bytes.len() - 16..bytes.len() - 8]);
            let len = u64::from_le_bytes(len_bytes) as usize;
            if len > 0 && len <= bytes.len() - 16 {
                let cut = bytes.len() - 16 - len;
                return fs::write(to, &bytes[..cut])
                    .map_err(|e| format!("Cannot copy the uninstaller: {e}"));
            }
        }
    }
    fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("Cannot copy the uninstaller: {e}"))
}

fn find_payload(running: &Path) -> Option<Payload> {
    let exe_name = "exif-data-remover.exe";
    if let Some(dir) = running.parent() {
        let direct = dir.join(exe_name);
        if direct.is_file() {
            return Some(Payload::File(direct));
        }
        for sub in ["payload", "resources", "bin"] {
            let p = dir.join(sub).join(exe_name);
            if p.is_file() {
                return Some(Payload::File(p));
            }
        }
    }
    embedded_payload(running).map(Payload::Bytes)
}

fn desktop_dir() -> Option<PathBuf> {
    let home = env::var_os("USERPROFILE").map(PathBuf::from)?;
    let candidate = home.join("Desktop");
    if candidate.is_dir() {
        return Some(candidate);
    }
    let od = env::var_os("OneDrive").map(PathBuf::from)?;
    let candidate = od.join("Desktop");
    if candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

fn desktop_shortcut() -> Option<PathBuf> {
    Some(desktop_dir()?.join(format!("{APP_NAME}.lnk")))
}

fn start_menu_shortcut() -> Option<PathBuf> {
    let appdata = env::var_os("APPDATA").map(PathBuf::from)?;
    Some(
        appdata
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(format!("{APP_NAME}.lnk")),
    )
}

fn ps_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn write_shortcut_script(target: &Path, workdir: &Path, lnk: &Path) -> String {
    format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Description='{}';$s.Save();",
        ps_quote(lnk),
        ps_quote(target),
        ps_quote(workdir),
        ps_quote(target),
        APP_NAME
    )
}

fn write_shortcuts(lnks: &[PathBuf], target: &Path, workdir: &Path) -> Result<(), String> {
    let mut script = String::new();
    for lnk in lnks {
        if let Some(parent) = lnk.parent() {
            let _ = fs::create_dir_all(parent);
        }
        script.push_str(&write_shortcut_script(target, workdir, lnk));
    }
    if script.is_empty() {
        return Ok(());
    }
    let status = hidden("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .status()
        .map_err(|e| format!("Cannot create shortcuts: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Cannot create shortcuts".into())
    }
}

fn remove_shortcuts() {
    if let Some(p) = desktop_shortcut() {
        let _ = fs::remove_file(p);
    }
    if let Some(p) = start_menu_shortcut() {
        let _ = fs::remove_file(p);
    }
}

fn install_impl(
    shortcut: bool,
    launch: bool,
    progress: &mut dyn FnMut(f32, &'static str),
) -> Result<String, String> {
    progress(0.06, "Preparing installer");
    let dir = install_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create install folder: {e}"))?;
    let running = env::current_exe().map_err(|e| format!("Cannot locate setup: {e}"))?;
    let target = app_exe();
    progress(0.2, "Copying application files");
    if !same_file(&running, &target) {
        let payload = find_payload(&running).ok_or_else(|| {
            "The app payload exif-data-remover.exe was not found next to setup.exe.".to_string()
        })?;
        match payload {
            Payload::File(path) => {
                fs::copy(&path, &target).map_err(|e| format!("Cannot copy the app: {e}"))?;
            }
            Payload::Bytes(bytes) => {
                fs::write(&target, bytes).map_err(|e| format!("Cannot copy the app: {e}"))?;
            }
        }
    }
    progress(0.5, "Installing uninstaller");
    let uninstaller = uninstall_exe();
    if !same_file(&running, &uninstaller) {
        fs::remove_file(&uninstaller).ok();
        copy_without_payload(&running, &uninstaller)?;
    }
    progress(0.68, "Creating shortcuts");
    let mut lnks = Vec::new();
    if shortcut {
        if let Some(lnk) = desktop_shortcut() {
            lnks.push(lnk);
        }
    }
    if let Some(lnk) = start_menu_shortcut() {
        lnks.push(lnk);
    }
    write_shortcuts(&lnks, &target, &dir)?;
    progress(0.84, "Registering with Windows");
    let mut total = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
    total += fs::metadata(&uninstaller).map(|m| m.len()).unwrap_or(0);
    let size_kb = ((total + 1023) / 1024).max(1).to_string();
    let icon = format!("{},0", target.display());
    let uninstall_str = format!("\"{}\" --uninstall", uninstaller.display());
    let quiet_str = format!("\"{}\" --uninstall --silent", uninstaller.display());
    let location = dir.to_string_lossy().to_string();
    reg_add(&["/v", "DisplayName", "/t", "REG_SZ", "/d", APP_NAME])?;
    reg_add(&["/v", "DisplayVersion", "/t", "REG_SZ", "/d", VERSION])?;
    reg_add(&["/v", "Publisher", "/t", "REG_SZ", "/d", APP_NAME])?;
    reg_add(&["/v", "DisplayIcon", "/t", "REG_SZ", "/d", &icon])?;
    reg_add(&["/v", "InstallLocation", "/t", "REG_SZ", "/d", &location])?;
    reg_add(&[
        "/v",
        "UninstallString",
        "/t",
        "REG_SZ",
        "/d",
        &uninstall_str,
    ])?;
    reg_add(&[
        "/v",
        "QuietUninstallString",
        "/t",
        "REG_SZ",
        "/d",
        &quiet_str,
    ])?;
    reg_add(&["/v", "EstimatedSize", "/t", "REG_DWORD", "/d", &size_kb])?;
    reg_add(&["/v", "NoModify", "/t", "REG_DWORD", "/d", "1"])?;
    reg_add(&["/v", "NoRepair", "/t", "REG_DWORD", "/d", "1"])?;
    progress(0.96, "Finishing up");
    if launch {
        Command::new(&target)
            .spawn()
            .map_err(|e| format!("Installed, but the app could not start: {e}"))?;
    }
    Ok(format!(
        "{} {} is installed for this account.",
        APP_NAME, VERSION
    ))
}

fn schedule_cleanup(dir: &Path) {
    let Ok(cur) = env::current_exe() else {
        return;
    };
    let tmp = env::temp_dir().join(format!(
        "exif-data-remover-cleanup-{}.exe",
        std::process::id()
    ));
    if fs::copy(&cur, &tmp).is_err() {
        return;
    }
    let _ = hidden(&tmp.to_string_lossy())
        .arg("--cleanup")
        .arg(dir)
        .spawn();
}

fn run_cleanup(dir: &Path) {
    for _ in 0..100 {
        if !dir.exists() {
            break;
        }
        let _ = fs::remove_dir_all(dir);
        if !dir.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    if let Ok(me) = env::current_exe() {
        let line = format!(
            "/C ping -n 2 127.0.0.1 >nul & del /f /q \"{}\"",
            me.display()
        );
        let _ = hidden("cmd").raw_arg(line).spawn();
    }
}

fn uninstall_impl(progress: &mut dyn FnMut(f32, &'static str)) -> Result<String, String> {
    progress(0.08, "Checking installation");
    let dir = install_dir();
    if !dir.exists() {
        remove_shortcuts();
        reg_delete();
        return Ok(format!("{} is not installed for this account.", APP_NAME));
    }
    progress(0.25, "Removing application files");
    let target = app_exe();
    if target.exists() && fs::remove_file(&target).is_err() {
        return Err(format!(
            "{} is still running. Close it and try again.",
            APP_NAME
        ));
    }
    progress(0.5, "Removing shortcuts");
    remove_shortcuts();
    progress(0.68, "Updating Windows settings");
    reg_delete();
    progress(0.82, "Cleaning up");
    let running = env::current_exe().unwrap_or_default();
    let uninstaller = uninstall_exe();
    if !same_file(&running, &uninstaller) {
        let _ = fs::remove_file(&uninstaller);
    }
    let _ = fs::remove_dir_all(&dir);
    schedule_cleanup(&dir);
    progress(0.96, "Finishing up");
    Ok(format!("{} was removed from this account.", APP_NAME))
}

fn rgba_image(bytes: &[u8]) -> ColorImage {
    let img = image::load_from_memory(bytes)
        .unwrap_or_else(|_| image::DynamicImage::ImageRgba8(image::RgbaImage::new(4, 4)))
        .to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    ColorImage::from_rgba_unmultiplied([w, h], img.as_raw())
}

fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(ICON_PNG)
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(4, 4));
    egui::IconData {
        rgba: img.as_raw().clone(),
        width: img.width(),
        height: img.height(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Install,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Secondary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Installed { launched: bool },
    Uninstalled,
}

enum WorkerMsg {
    Progress(f32, &'static str),
    Finished(Result<String, String>, Finish),
}

#[derive(Clone)]
enum Outcome {
    Success(String, Finish),
    Failure(String),
}

struct SetupApp {
    mode: Mode,
    desktop_shortcut: bool,
    launch_after: bool,
    outcome: Option<Outcome>,
    working: bool,
    target_progress: f32,
    shown_progress: f32,
    status_text: String,
    rx: Option<Receiver<WorkerMsg>>,
    pending_finish: Option<(Result<String, String>, Finish)>,
    mark_tex: TextureHandle,
    applied_scale: f32,
    scale_frames: u32,
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn hash01(n: u32) -> f32 {
    let x = n.wrapping_mul(2654435761) ^ (n >> 7).wrapping_mul(2246822519);
    ((x >> 8) & 0xFFFF) as f32 / 65535.0
}

const RUST_DEEP: Color32 = Color32::from_rgb(74, 30, 14);
const RUST_MID: Color32 = Color32::from_rgb(143, 52, 20);
const RUST_HOT: Color32 = Color32::from_rgb(199, 74, 31);
const RUST_BRIGHT: Color32 = Color32::from_rgb(232, 106, 42);

fn paint_metal_bar(p: &Painter, rect: Rect) {
    let radius = CornerRadius::same(theme::R_SMALL);
    let bands = 16u32;
    for i in 0..bands {
        let t0 = i as f32 / bands as f32;
        let t1 = (i + 1) as f32 / bands as f32;
        let top = rect.top() + rect.height() * t0;
        let bottom = rect.top() + rect.height() * t1;
        let shade = if t0 < 0.45 {
            lerp_color(
                Color32::from_rgb(68, 72, 79),
                Color32::from_rgb(36, 38, 43),
                t0 / 0.45,
            )
        } else {
            lerp_color(
                Color32::from_rgb(36, 38, 43),
                Color32::from_rgb(17, 18, 21),
                (t0 - 0.45) / 0.55,
            )
        };
        p.rect_filled(
            Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), bottom)),
            0.0,
            shade,
        );
    }
    for i in 0..64u32 {
        let y = rect.top() + 1.0 + hash01(i * 5 + 1) * (rect.height() - 2.0);
        let x0 = rect.left() + hash01(i * 5 + 2) * rect.width() * 0.75;
        let len = 14.0 + hash01(i * 5 + 3) * rect.width() * 0.35;
        let light = hash01(i * 5 + 4) > 0.42;
        let color = if light {
            Color32::from_white_alpha(10 + (hash01(i * 5 + 5) * 14.0) as u8)
        } else {
            Color32::from_black_alpha(46)
        };
        p.line_segment(
            [
                pos2(x0, y),
                pos2((x0 + len).min(rect.left() + rect.width() - 2.0), y),
            ],
            Stroke::new(1.0, color),
        );
    }
    let sheen = Rect::from_min_max(
        pos2(rect.left(), rect.top() + 1.0),
        pos2(rect.right(), rect.top() + rect.height() * 0.42),
    );
    p.rect_filled(sheen, radius, Color32::from_white_alpha(6));
}

fn rust_shade(seed: u32) -> Color32 {
    match seed % 5 {
        0 => RUST_DEEP,
        1 => RUST_MID,
        2 => RUST_HOT,
        3 => Color32::from_rgb(110, 42, 18),
        _ => RUST_BRIGHT,
    }
}

fn paint_rust_bar(p: &Painter, rect: Rect, progress: f32, time: f32, active: bool) {
    let radius = CornerRadius::same(theme::R_SMALL);
    let progress = progress.clamp(0.0, 1.0);
    paint_metal_bar(p, rect);
    let width = rect.width();
    let filled = width * progress;
    let edge = rect.left() + filled;

    if filled > 1.0 {
        let clip = Rect::from_min_max(rect.min, pos2(edge, rect.max.y));
        let rp = p.with_clip_rect(clip);
        let base = lerp_color(RUST_DEEP, RUST_MID, 0.45 + 0.15 * (time * 1.8).sin());
        rp.rect_filled(rect, radius, base);
        let band_top = rect.top() + rect.height() * 0.48;
        let lower = Rect::from_min_max(
            pos2(rect.left(), band_top),
            pos2(rect.right(), rect.bottom()),
        );
        rp.rect_filled(
            lower,
            radius,
            Color32::from_rgb(130, 47, 18).gamma_multiply(0.9),
        );
        let count = 70u32;
        for i in 0..count {
            let fx = hash01(i * 11 + 1);
            let fy = hash01(i * 11 + 2);
            let fr = hash01(i * 11 + 3);
            let cx = rect.left() + fx * width;
            let cy = rect.top() + 2.5 + fy * (rect.height() - 5.0);
            let r = 1.6 + fr * 5.2;
            let color = rust_shade(i * 11 + 4);
            rp.circle_filled(pos2(cx, cy), r, color.gamma_multiply(0.92));
            if fr > 0.55 {
                rp.circle_filled(
                    pos2(cx - r * 0.25, cy - r * 0.25),
                    r * 0.34,
                    Color32::from_rgb(255, 148, 74).gamma_multiply(0.55),
                );
            }
        }
        let speed = if active { 1.0 } else { 0.18 };
        let sweep = ((time * speed * 0.55).fract() * 1.6 - 0.3) * width + rect.left();
        let slant = 12.0;
        let band = vec![
            pos2(sweep - 16.0, rect.top()),
            pos2(sweep, rect.top()),
            pos2(sweep - slant, rect.bottom()),
            pos2(sweep - slant - 16.0, rect.bottom()),
        ];
        rp.add(egui::Shape::convex_polygon(
            band,
            Color32::from_white_alpha(18),
            Stroke::NONE,
        ));
        let top_gloss = Rect::from_min_max(
            pos2(rect.left(), rect.top() + 1.0),
            pos2(rect.right(), rect.top() + rect.height() * 0.38),
        );
        rp.rect_filled(top_gloss, radius, Color32::from_white_alpha(15));
        if progress < 0.995 {
            let pulse = 0.55 + 0.45 * (time * 5.0).sin();
            rp.rect_filled(
                Rect::from_min_max(pos2(edge - 2.0, rect.top()), pos2(edge, rect.bottom())),
                0.0,
                Color32::from_rgb(255, 128, 52).gamma_multiply(pulse),
            );
        }
        if progress < 0.985 && active {
            for i in 0..18u32 {
                let seed = hash01(i * 7 + 31) * std::f32::consts::TAU;
                let creep = 0.5 + 0.5 * (time * 2.2 + seed).sin();
                let reach = 1.0 + creep * (2.0 + 4.5 * hash01(i * 7 + 33));
                let cy = rect.top() + 4.0 + hash01(i * 7 + 34) * (rect.height() - 8.0);
                let r = 1.6 + hash01(i * 7 + 35) * 2.4;
                let color = rust_shade(i * 7 + 32);
                p.circle_filled(pos2(edge + reach, cy), r, color.gamma_multiply(0.95));
                if hash01(i * 7 + 36) > 0.6 {
                    p.circle_filled(
                        pos2(edge + reach * 0.5, cy + r * 0.6),
                        r * 0.55,
                        RUST_HOT.gamma_multiply(0.9),
                    );
                }
            }
        }
    }
    p.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
}

fn paint_status(
    ui: &mut egui::Ui,
    progress: f32,
    label: &str,
    time: f32,
    active: bool,
    done: bool,
    failed: bool,
) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        let color = if failed {
            theme::ERROR
        } else if done {
            Color32::from_rgb(158, 226, 178)
        } else {
            theme::TEXT_DIM
        };
        ui.label(RichText::new(label).color(color).size(11.2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let pct = format!("{:.0}%", (progress * 100.0).round());
            ui.label(
                RichText::new(pct)
                    .color(if done {
                        Color32::from_rgb(158, 226, 178)
                    } else {
                        theme::MUTED
                    })
                    .size(11.0),
            );
        });
    });
    ui.add_space(5.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    paint_rust_bar(ui.painter(), rect, progress, time, active);
    ui.add_space(2.0);
}

fn paint_check_badge(p: &Painter, center: egui::Pos2, radius: f32, green: bool) {
    if green {
        p.circle_filled(
            center + vec2(0.0, 1.5),
            radius,
            Color32::from_black_alpha(90),
        );
        p.circle_filled(center, radius, GREEN_DARK);
        p.circle_filled(center, radius - 1.2, GREEN);
        let c = center;
        let a = c + vec2(-radius * 0.42, radius * 0.02);
        let b = c + vec2(-radius * 0.12, radius * 0.32);
        let d = c + vec2(radius * 0.46, -radius * 0.3);
        let stroke = Stroke::new(radius * 0.24, Color32::WHITE);
        p.line_segment([a, b], stroke);
        p.line_segment([b, d], stroke);
        p.circle_filled(a, stroke.width * 0.5, Color32::WHITE);
        p.circle_filled(b, stroke.width * 0.5, Color32::WHITE);
        p.circle_filled(d, stroke.width * 0.5, Color32::WHITE);
    } else {
        p.circle_filled(center, radius, Color32::from_rgb(92, 30, 28));
        p.circle_stroke(center, radius - 1.0, Stroke::new(1.5, theme::ERROR));
        let s = radius * 0.36;
        let stroke = Stroke::new(radius * 0.2, theme::ERROR);
        p.line_segment([center + vec2(-s, -s), center + vec2(s, s)], stroke);
        p.line_segment([center + vec2(-s, s), center + vec2(s, -s)], stroke);
    }
}

fn button(
    ui: &mut egui::Ui,
    label: &str,
    kind: Btn,
    enabled: bool,
    width: f32,
    height: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let hovered = enabled && resp.hovered();
    let down = enabled && resp.is_pointer_button_down_on();
    let radius = CornerRadius::same(theme::R_CONTROL);
    let (fill, stroke, fg) = if !enabled {
        (theme::PANEL, theme::BORDER_DIM, theme::DIM)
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
        }
    };
    let p = ui.painter();
    p.rect_filled(rect, radius, fill);
    p.rect_stroke(rect, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.5, FontFamily::Proportional),
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

impl SetupApp {
    fn new(cc: &eframe::CreationContext<'_>, mode: Mode) -> Self {
        theme::configure_fonts(&cc.egui_ctx);
        theme::configure_style(&cc.egui_ctx);
        let mark_tex =
            cc.egui_ctx
                .load_texture("brand-mark", rgba_image(MARK_PNG), TextureOptions::LINEAR);
        Self {
            mode,
            desktop_shortcut: true,
            launch_after: true,
            outcome: None,
            working: false,
            target_progress: 0.0,
            shown_progress: 0.0,
            status_text: String::new(),
            rx: None,
            pending_finish: None,
            mark_tex,
            applied_scale: 0.0,
            scale_frames: 0,
        }
    }

    fn auto_scale(&mut self, ctx: &egui::Context) {
        let Some(size) = ctx.input(|i| i.viewport().monitor_size) else {
            return;
        };
        self.scale_frames = self.scale_frames.saturating_add(1);
        if self.applied_scale > 0.0 && self.scale_frames % 45 != 0 {
            return;
        }
        let native = size * ctx.zoom_factor();
        let scale = theme::resolution_scale(
            native.x.round().max(1.0) as u32,
            native.y.round().max(1.0) as u32,
        );
        if (scale - self.applied_scale).abs() > 0.01 {
            self.applied_scale = scale;
            ctx.set_zoom_factor(scale);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(BASE_W, BASE_H)));
            ctx.request_repaint();
        }
    }

    fn close(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn set_mode(&mut self, mode: Mode, ctx: &egui::Context) {
        self.mode = mode;
        self.outcome = None;
        self.working = false;
        self.rx = None;
        self.pending_finish = None;
        self.target_progress = 0.0;
        self.shown_progress = 0.0;
        self.status_text.clear();
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(BASE_W, BASE_H)));
    }

    fn start_install(&mut self, ctx: &egui::Context) {
        if self.working {
            return;
        }
        self.working = true;
        self.outcome = None;
        self.pending_finish = None;
        self.target_progress = 0.02;
        self.status_text = "Starting installer".into();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let shortcut = self.desktop_shortcut;
        let launch = self.launch_after;
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let mut report = |value: f32, label: &'static str| {
                let _ = tx.send(WorkerMsg::Progress(value, label));
                ctx2.request_repaint();
                thread::sleep(Duration::from_millis(110));
            };
            let result = install_impl(shortcut, launch, &mut report);
            if result.is_ok() && launch {
                thread::sleep(Duration::from_millis(240));
            }
            let _ = tx.send(WorkerMsg::Finished(
                result,
                Finish::Installed { launched: launch },
            ));
            ctx2.request_repaint();
        });
    }

    fn start_uninstall(&mut self, ctx: &egui::Context) {
        if self.working {
            return;
        }
        self.working = true;
        self.outcome = None;
        self.pending_finish = None;
        self.target_progress = 0.02;
        self.status_text = "Starting uninstall".into();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let mut report = |value: f32, label: &'static str| {
                let _ = tx.send(WorkerMsg::Progress(value, label));
                ctx2.request_repaint();
                thread::sleep(Duration::from_millis(110));
            };
            let result = uninstall_impl(&mut report);
            let _ = tx.send(WorkerMsg::Finished(result, Finish::Uninstalled));
            ctx2.request_repaint();
        });
    }

    fn poll_worker(&mut self, ctx: &egui::Context, dt: f32) {
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(WorkerMsg::Progress(value, label)) => {
                        self.target_progress = self.target_progress.max(value);
                        self.status_text = label.to_string();
                    }
                    Ok(WorkerMsg::Finished(result, finish)) => {
                        self.pending_finish = Some((result, finish));
                        self.target_progress = 1.0;
                        self.status_text = match finish {
                            Finish::Installed { .. } => "Installed".into(),
                            Finish::Uninstalled => "Uninstalled".into(),
                        };
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.rx = None;
                        if self.working && self.pending_finish.is_none() {
                            self.working = false;
                            self.outcome = Some(Outcome::Failure(
                                "The installer stopped unexpectedly. Please run it again."
                                    .to_string(),
                            ));
                        }
                        break;
                    }
                }
            }
        }
        if self.working {
            let diff = self.target_progress - self.shown_progress;
            let step = if diff.abs() < 0.0005 {
                diff
            } else {
                (diff * (dt * 9.0).min(1.0)).max(0.0008)
            };
            self.shown_progress += step;
            if self.pending_finish.is_some() && self.shown_progress >= 0.992 {
                self.shown_progress = 1.0;
                if let Some((result, finish)) = self.pending_finish.take() {
                    self.working = false;
                    self.rx = None;
                    self.outcome = Some(match result {
                        Ok(msg) => Outcome::Success(msg, finish),
                        Err(err) => Outcome::Failure(err),
                    });
                }
            }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

impl eframe::App for SetupApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.auto_scale(ctx);
        let dt = ctx.input(|i| i.stable_dt).clamp(0.004, 0.08);
        let time = ctx.input(|i| i.time) as f32;
        self.poll_worker(ctx, dt);

        egui::CentralPanel::default_margins()
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(22, 16)),
            )
            .show(ui, |ui| {
                let full_w = ui.available_width();
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(56.0, 32.0), Sense::hover());
                    ui.painter().image(
                        self.mark_tex.id(),
                        r,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("EXIF Data Remover Setup")
                                .color(theme::TEXT)
                                .size(15.5)
                                .strong(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", VERSION))
                                .color(theme::MUTED)
                                .size(11.5),
                        );
                    });
                });
                ui.add_space(8.0);
                let (line, _) = ui.allocate_exact_size(vec2(full_w, 1.0), Sense::hover());
                ui.painter().hline(
                    line.x_range(),
                    line.center().y,
                    Stroke::new(1.0, theme::BORDER_DIM),
                );
                ui.add_space(12.0);

                if let Some(outcome) = self.outcome.clone() {
                    match outcome {
                        Outcome::Success(msg, finish) => {
                            let uninstalled = finish == Finish::Uninstalled;
                            let launched = matches!(finish, Finish::Installed { launched: true });
                            ui.horizontal(|ui| {
                                let (badge, _) =
                                    ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                                paint_check_badge(
                                    ui.painter(),
                                    badge.center(),
                                    13.0,
                                    true,
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(if uninstalled {
                                        "Uninstalled"
                                    } else {
                                        "Installed"
                                    })
                                    .color(theme::TEXT)
                                    .size(16.0)
                                    .strong(),
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new(msg).color(theme::TEXT_DIM).size(12.0));
                            ui.add_space(6.0);
                            let detail = if uninstalled {
                                "Shortcuts and the entry in Settings > Apps were removed. Your files were not touched.".to_string()
                            } else {
                                "You can launch it from the Start menu or the desktop shortcut, and remove it any time from Settings > Apps.".to_string()
                            };
                            ui.label(RichText::new(detail).color(theme::MUTED).size(11.2));
                            ui.add_space(18.0);
                            paint_status(
                                ui,
                                1.0,
                                if uninstalled {
                                    "Removal complete"
                                } else {
                                    "Installation complete"
                                },
                                time,
                                false,
                                true,
                                false,
                            );
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                let close_label = if launched { "Close" } else { "Finish" };
                                if button(ui, close_label, Btn::Primary, true, 150.0, 38.0)
                                    .clicked()
                                {
                                    self.close(ctx);
                                }
                                if !uninstalled
                                    && !launched
                                    && button(ui, "Launch app", Btn::Secondary, true, 150.0, 38.0)
                                        .clicked()
                                {
                                    if let Ok(exe) = fs::canonicalize(app_exe()) {
                                        let _ = Command::new(exe).spawn();
                                    }
                                    self.close(ctx);
                                }
                            });
                        }
                        Outcome::Failure(err) => {
                            ui.horizontal(|ui| {
                                let (badge, _) =
                                    ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                                paint_check_badge(ui.painter(), badge.center(), 13.0, false);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Setup could not finish")
                                        .color(theme::TEXT)
                                        .size(16.0)
                                        .strong(),
                                );
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new(err).color(theme::TEXT_DIM).size(12.0));
                            ui.add_space(18.0);
                            paint_status(
                                ui,
                                self.shown_progress,
                                "Stopped",
                                time,
                                false,
                                false,
                                true,
                            );
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                if button(ui, "Try again", Btn::Primary, true, 140.0, 38.0)
                                    .clicked()
                                {
                                    self.outcome = None;
                                    self.shown_progress = 0.0;
                                    self.target_progress = 0.0;
                                }
                                if button(ui, "Close", Btn::Secondary, true, 120.0, 38.0).clicked()
                                {
                                    self.close(ctx);
                                }
                            });
                        }
                    }
                    return;
                }

                if self.working {
                    let uninstalling = self.mode == Mode::Uninstall;
                    ui.label(
                        RichText::new(if uninstalling {
                            format!("Uninstalling {}", APP_NAME)
                        } else {
                            format!("Installing {}", APP_NAME)
                        })
                        .color(theme::TEXT)
                        .size(16.0)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(if uninstalling {
                            "Removing the app, its shortcuts and the Windows entry for your account."
                        } else {
                            "Copying the app into your account, creating shortcuts and registering it with Windows."
                        })
                        .color(theme::TEXT_DIM)
                        .size(12.0),
                    );
                    ui.add_space(20.0);
                    let (card, _) =
                        ui.allocate_exact_size(vec2(full_w, 76.0), Sense::hover());
                    let cp = ui.painter();
                    cp.rect_filled(card, CornerRadius::same(theme::R_CARD), theme::PANEL);
                    cp.rect_stroke(
                        card,
                        CornerRadius::same(theme::R_CARD),
                        Stroke::new(1.0, theme::BORDER_DIM),
                        StrokeKind::Inside,
                    );
                    let inner = Rect::from_min_max(
                        pos2(card.left() + 14.0, card.top() + 12.0),
                        pos2(card.right() - 14.0, card.bottom() - 10.0),
                    );
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    paint_status(
                        &mut child,
                        self.shown_progress,
                        &self.status_text,
                        time,
                        true,
                        false,
                        false,
                    );
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("This only takes a moment. No administrator rights are needed.")
                            .color(theme::MUTED)
                            .size(11.0),
                    );
                    return;
                }

                match self.mode {
                    Mode::Install => {
                        ui.label(
                            RichText::new(format!("Install {}", APP_NAME))
                                .color(theme::TEXT)
                                .size(16.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Installs the app for your Windows account, adds a Start menu entry and lets you remove it from Settings > Apps.",
                            )
                            .color(theme::TEXT_DIM)
                            .size(12.0),
                        );
                        ui.add_space(12.0);
                        let (card, _) =
                            ui.allocate_exact_size(vec2(full_w, 50.0), Sense::hover());
                        ui.painter().rect_filled(
                            card,
                            CornerRadius::same(theme::R_CARD),
                            theme::PANEL,
                        );
                        ui.painter().rect_stroke(
                            card,
                            CornerRadius::same(theme::R_CARD),
                            Stroke::new(1.0, theme::BORDER_DIM),
                            StrokeKind::Inside,
                        );
                        let dir_text = install_dir().to_string_lossy().to_string();
                        let cp = ui.painter();
                        cp.text(
                            pos2(card.left() + 14.0, card.top() + 9.0),
                            Align2::LEFT_TOP,
                            "Install location",
                            FontId::new(10.5, FontFamily::Proportional),
                            theme::MUTED,
                        );
                        cp.text(
                            pos2(card.left() + 14.0, card.top() + 25.0),
                            Align2::LEFT_TOP,
                            dir_text,
                            FontId::new(11.2, FontFamily::Proportional),
                            theme::TEXT,
                        );
                        ui.add_space(12.0);
                        ui.checkbox(
                            &mut self.desktop_shortcut,
                            RichText::new("Create a desktop shortcut")
                                .color(theme::TEXT_DIM)
                                .size(12.0),
                        );
                        ui.add_space(2.0);
                        ui.checkbox(
                            &mut self.launch_after,
                            RichText::new(format!("Launch {} after install", APP_NAME))
                                .color(theme::TEXT_DIM)
                                .size(12.0),
                        );
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if button(ui, "Install", Btn::Primary, true, 160.0, 40.0).clicked() {
                                self.start_install(ctx);
                            }
                            if button(ui, "Uninstall", Btn::Secondary, true, 120.0, 40.0).clicked()
                            {
                                self.set_mode(Mode::Uninstall, ctx);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if button(ui, "Close", Btn::Secondary, true, 90.0, 40.0)
                                        .clicked()
                                    {
                                        self.close(ctx);
                                    }
                                },
                            );
                        });
                    }
                    Mode::Uninstall => {
                        let installed = app_exe().is_file();
                        ui.label(
                            RichText::new(format!("Uninstall {}", APP_NAME))
                                .color(theme::TEXT)
                                .size(16.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Removes the app, its shortcuts and the entry in Settings > Apps from this Windows account. Your cleaned photos and other files are left untouched.",
                            )
                            .color(theme::TEXT_DIM)
                            .size(12.0),
                        );
                        ui.add_space(14.0);
                        let status = if installed {
                            format!("Installed at {}", install_dir().display())
                        } else {
                            format!("{} is not installed for this account.", APP_NAME)
                        };
                        ui.label(RichText::new(status).color(theme::MUTED).size(11.5));
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if button(ui, "Uninstall", Btn::Primary, installed, 160.0, 40.0)
                                .clicked()
                            {
                                self.start_uninstall(ctx);
                            }
                            if button(ui, "Back", Btn::Secondary, true, 90.0, 40.0).clicked() {
                                self.set_mode(Mode::Install, ctx);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if button(ui, "Close", Btn::Secondary, true, 90.0, 40.0)
                                        .clicked()
                                    {
                                        self.close(ctx);
                                    }
                                },
                            );
                        });
                    }
                }
                ui.add_space(14.0);
                ui.label(
                    RichText::new(format!(
                        "{} {}  |  Offline and local  |  No telemetry",
                        APP_NAME, VERSION
                    ))
                    .color(theme::DIM)
                    .size(10.0),
                );
            });
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(pos) = args.iter().position(|a| a == "--cleanup") {
        if let Some(dir) = args.get(pos + 1) {
            run_cleanup(Path::new(dir));
        }
        std::process::exit(0);
    }
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let named_uninstall = env::current_exe()
        .ok()
        .and_then(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().eq_ignore_ascii_case("uninstall.exe"))
        })
        .unwrap_or(false);
    let uninstall_mode = has("--uninstall") || named_uninstall;
    if has("--silent") {
        let mut noop = |_: f32, _: &str| {};
        let result = if uninstall_mode {
            uninstall_impl(&mut noop)
        } else {
            install_impl(true, false, &mut noop)
        };
        match result {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    let mode = if uninstall_mode {
        Mode::Uninstall
    } else {
        Mode::Install
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{} Setup", APP_NAME))
            .with_app_id("exif-data-remover-setup")
            .with_inner_size([BASE_W, BASE_H])
            .with_min_inner_size([BASE_W, BASE_H])
            .with_maximize_button(false)
            .with_resizable(false)
            .with_icon(window_icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "EXIF Data Remover Setup",
        options,
        Box::new(move |cc| Ok(Box::new(SetupApp::new(cc, mode)))),
    )
}
