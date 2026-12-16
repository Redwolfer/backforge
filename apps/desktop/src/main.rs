//! Backforge desktop entry point: egui shell on the main thread, background
//! work on the `bf-app` runtime.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use eframe::egui;

struct DesktopApp {
    _backend: bf_app::Backend,
}

impl eframe::App for DesktopApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Backforge");
            ui.label("Phase 1 skeleton. API client comes next.");
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Backforge")
            .with_inner_size([1200.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Backforge",
        options,
        Box::new(|cc| {
            // The backend wakes the UI through this context.
            let ctx = cc.egui_ctx.clone();
            let repaint: bf_app::RepaintFn = Arc::new(move || ctx.request_repaint());
            let backend = bf_app::Backend::start(bf_app::Services::os_default()?, repaint)?;
            Ok(Box::new(DesktopApp { _backend: backend }))
        }),
    )
}
