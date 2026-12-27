#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod browse;
mod config;
mod icons;
mod installer;
mod stardew;
mod theme;

use app::LmmApp;
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LMM")
            .with_app_id("lmm")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([760.0, 600.0])
            .with_icon(icons::app_icon()),
        renderer: eframe::Renderer::Glow,
        centered: true,
        system_font_fallback: false,
        ..Default::default()
    };

    eframe::run_native("LMM", options, Box::new(|cc| Ok(Box::new(LmmApp::new(cc)))))
}
