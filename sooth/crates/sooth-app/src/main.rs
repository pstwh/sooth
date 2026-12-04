#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod commands;
mod editor;
mod i18n;
mod markdown;
mod media;
mod memo;
mod plugins;
mod review;
mod services;
mod settings;
mod views;
#[cfg(windows)]
mod windows_icon;
mod workspace;

fn load_icon() -> Option<image::RgbaImage> {
    image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()
        .map(|i| i.to_rgba8())
}

fn report_startup_error(error: &eframe::Error) {
    sooth_i18n::apply(&settings::AppSettings::load().language);
    let message = i18n::tf("startup.window_failed", &[("error", error)]);
    eprintln!("{message}");
    let dir = settings::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("startup-error.log"), format!("{message}\n"));
    #[cfg(windows)]
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("sooth")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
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
    let result = eframe::run_native(
        "sooth",
        options,
        Box::new(move |cc| {
            #[cfg(windows)]
            windows_icon::apply(cc);
            Ok(Box::new(app::App::new(cc, icon)))
        }),
    );
    if let Err(error) = &result {
        report_startup_error(error);
    }
    result
}
