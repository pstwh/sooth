#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod commands;
mod editor;
mod markdown;
mod media;
mod memo;
mod plugins;
mod review;
mod services;
mod settings;
mod views;
mod workspace;

fn load_icon() -> Option<image::RgbaImage> {
    image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()
        .map(|i| i.to_rgba8())
}

fn main() -> eframe::Result {
    settings::migrate_legacy();
    let icon = load_icon();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("sooth")
        .with_app_id("sooth")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Some(icon) = &icon {
        viewport = viewport.with_icon(egui::IconData {
            rgba: icon.as_raw().clone(),
            width: icon.width(),
            height: icon.height(),
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        system_font_fallback: false,
        ..Default::default()
    };
    eframe::run_native(
        "sooth",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, icon)))),
    )
}
