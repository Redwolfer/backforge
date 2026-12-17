//! Backforge desktop entry point: egui shell on the main thread, background
//! work on the `bf-app` runtime. View code only (ARCHITECTURE.md).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod editors;
mod tab;
mod widgets;

use std::sync::Arc;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Backforge")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Backforge",
        options,
        Box::new(|cc| {
            // The backend wakes the UI through this context.
            let ctx = cc.egui_ctx.clone();
            let repaint: bf_app::RepaintFn = Arc::new(move || ctx.request_repaint());
            // BACKFORGE_DATA_DIR: separate app data, no OS keychain (testing,
            // portable use). Workspaces are folders chosen in the app either way.
            let services = match std::env::var_os("BACKFORGE_DATA_DIR") {
                Some(dir) => bf_app::Services::at(std::path::Path::new(&dir))?,
                None => bf_app::Services::os_default()?,
            };
            init_logging(&services.log_dir());
            let backend = bf_app::Backend::start(services, repaint)?;
            Ok(Box::new(app::DesktopApp::new(backend)))
        }),
    )
}

/// Logs to `<app data>/logs/backforge.log` (INFO and up). The previous log
/// is kept as `backforge.old.log` once the file passes 5 MB. Logging never
/// stops the app: on any error it is simply off.
fn init_logging(dir: &std::path::Path) {
    const MAX_LOG: u64 = 5 * 1024 * 1024;
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join("backforge.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG) {
        let _ = std::fs::rename(&path, dir.join("backforge.old.log"));
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .try_init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Backforge started");
}
