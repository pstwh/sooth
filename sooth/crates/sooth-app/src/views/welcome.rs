use std::path::PathBuf;

use egui::{Align2, Color32, CursorIcon, Frame, Margin, RichText, Sense, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{glass, icons, widgets};

use crate::app::App;
use crate::i18n::{t, tf};
use crate::views::dialogs::Dialog;

fn obsidian_vaults() -> Vec<PathBuf> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<PathBuf>)>> = std::sync::Mutex::new(None);
    let mut cached = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, vaults)) = cached.as_ref()
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return vaults.clone();
    }
    let vaults = read_obsidian_vaults();
    *cached = Some((std::time::Instant::now(), vaults.clone()));
    vaults
}

fn read_obsidian_vaults() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(&home).join(".config/obsidian/obsidian.json"));
        candidates.push(PathBuf::from(&home).join(".var/app/md.obsidian.Obsidian/config/obsidian/obsidian.json"));
        candidates.push(PathBuf::from(&home).join("Library/Application Support/obsidian/obsidian.json"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("obsidian/obsidian.json"));
    }
    let mut vaults = Vec::new();
    for file in candidates {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(map) = value.get("vaults").and_then(|v| v.as_object()) {
            for entry in map.values() {
                if let Some(path) = entry.get("path").and_then(|p| p.as_str()) {
                    let path = PathBuf::from(path);
                    if path.is_dir() && !vaults.contains(&path) {
                        vaults.push(path);
                    }
                }
            }
        }
    }
    vaults
}

fn vault_row(ui: &mut Ui, palette: &Palette, path: &str, badge: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 10, palette.fill);
    }
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    ui.painter().text(
        pos2(rect.min.x + 20.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::ARCHIVE,
        theme::regular(17.0),
        palette.accent,
    );
    widgets::text_truncated(
        ui.painter(),
        pos2(rect.min.x + 40.0, rect.min.y + 15.0),
        Align2::LEFT_CENTER,
        name,
        theme::semibold(13.5),
        palette.text,
        rect.width() - 150.0,
    );
    let galley = ui.painter().layout(
        path.to_string(),
        theme::regular(11.5),
        palette.text_tertiary,
        rect.width() - 140.0,
    );
    ui.painter()
        .with_clip_rect(rect)
        .galley(pos2(rect.min.x + 40.0, rect.min.y + 24.0), galley, Color32::PLACEHOLDER);
    if !badge.is_empty() {
        let chip = ui
            .painter()
            .layout_no_wrap(badge.to_string(), theme::medium(10.5), palette.text_secondary);
        let chip_rect = egui::Rect::from_min_size(
            pos2(rect.max.x - chip.size().x - 22.0, rect.center().y - 9.0),
            vec2(chip.size().x + 12.0, 18.0),
        );
        ui.painter().rect_filled(chip_rect, 9, palette.fill_strong);
        ui.painter().galley(
            chip_rect.min + vec2(6.0, 9.0 - chip.size().y / 2.0),
            chip,
            palette.text_secondary,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let screen = ui.max_rect();
    let width = 560.0f32.min(screen.width() - 40.0);
    let card = egui::Rect::from_center_size(screen.center(), vec2(width, (screen.height() - 80.0).min(640.0)));
    ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
        Frame::new()
            .fill(palette.glass_surface)
            .corner_radius(20)
            .shadow(palette.sheet_shadow())
            .inner_margin(Margin::same(28))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                glass::sheen(ui.painter(), rect, 20, if palette.dark { 0.03 } else { 0.2 });
                ui.set_width(width - 56.0);
                ui.horizontal(|ui| {
                    if let Some(logo) = &app.logo {
                        let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                        ui.painter().image(
                            logo.id(),
                            rect,
                            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("sooth").font(theme::bold(26.0)).color(palette.text));
                        ui.label(
                            RichText::new(t("welcome.tagline"))
                                .font(theme::regular(12.5))
                                .color(palette.text_secondary),
                        );
                    });
                });
                ui.add_space(18.0);
                if let Some(path) = &app.scanning {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(
                            RichText::new(tf("welcome.indexing", &[("path", &path.display())]))
                                .color(palette.text_secondary),
                        );
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    if widgets::Button::primary(t("welcome.open_folder"))
                        .icon(icons::FOLDER_OPEN)
                        .show(ui)
                        .clicked()
                        && let Some(folder) = rfd::FileDialog::new().set_title(t("welcome.open_folder")).pick_folder()
                    {
                        app.open_vault(folder);
                    }
                    if widgets::Button::new(t("welcome.create_vault"))
                        .icon(icons::PLUS)
                        .show(ui)
                        .clicked()
                    {
                        let parent = std::env::var("HOME").unwrap_or_default();
                        app.dialog = Some(Dialog::CreateVault {
                            parent,
                            name: t("content.new_vault").into(),
                        });
                    }
                    if widgets::Button::new(t("welcome.clone_github"))
                        .icon(icons::GITHUB_LOGO)
                        .show(ui)
                        .clicked()
                    {
                        let parent = std::env::var("HOME").unwrap_or_default();
                        app.dialog = Some(Dialog::CloneVault {
                            url: String::new(),
                            parent,
                            name: String::new(),
                            running: false,
                        });
                    }
                });
                ui.add_space(18.0);
                let recent: Vec<String> = app
                    .settings
                    .vaults
                    .iter()
                    .filter(|v| std::path::Path::new(v).is_dir())
                    .cloned()
                    .collect();
                let obsidian: Vec<String> = obsidian_vaults()
                    .into_iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .filter(|p| !recent.contains(p))
                    .collect();
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    if !recent.is_empty() {
                        widgets::section_title(ui, t("welcome.recent"));
                        for vault in &recent {
                            if vault_row(ui, &palette, vault, "") {
                                app.open_vault(vault.into());
                            }
                        }
                        ui.add_space(10.0);
                    }
                    if !obsidian.is_empty() {
                        widgets::section_title(ui, t("welcome.obsidian_vaults"));
                        for vault in &obsidian {
                            if vault_row(ui, &palette, vault, "Obsidian") {
                                app.open_vault(vault.into());
                            }
                        }
                    }
                });
            });
    });
}
