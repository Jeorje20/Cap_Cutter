#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod color;
mod looks;
mod presets;
mod project;

use app::CapCutCutterApp;
use eframe::egui;
use std::path::PathBuf;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let initial_path: Option<PathBuf> = std::env::args().nth(1).map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CapCut Cutter")
        .with_inner_size([1220.0, 820.0])
        .with_min_inner_size([860.0, 560.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "CapCut Cutter",
        options,
        Box::new(move |cc| Ok(Box::new(CapCutCutterApp::new(cc, initial_path)))),
    )
}
