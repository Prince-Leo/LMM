#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app;
mod backup;
mod browse;
mod config;
mod downloads;
mod file_dialog;
mod icons;
mod installer;
mod localize;
mod mods;
mod net;
mod nxm;
#[cfg(target_os = "windows")]
mod registry;
mod stardew;
mod theme;
mod url_utils;

use app::LmmApp;
use eframe::egui;

fn main() -> eframe::Result {
    if nxm::initialize() == nxm::StartupMode::Forwarded {
        return Ok(());
    }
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
