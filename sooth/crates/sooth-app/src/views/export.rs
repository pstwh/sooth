use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use egui::{Align, Frame, Id, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::i18n::{t, tf};
use crate::services::pdf::{self, PageSetup, Style};
use crate::workspace::TabKind;

pub struct ExportState {
    pub path: String,
    styles: Vec<Style>,
    error: Option<String>,
    running: Option<Receiver<Result<PathBuf, String>>>,
}

pub fn open(app: &mut App, path: &str) {
    if !path.ends_with(".md") || path.ends_with(".excalidraw.md") {
        app.error(t("export.markdown_only"));
        return;
    }
    let root = app.vault.as_ref().map(|v| v.root.clone());
    app.export = Some(ExportState {
        path: path.to_string(),
        styles: pdf::list_styles(root.as_deref()),
        error: None,
        running: None,
    });
}

fn current_text(app: &App, path: &str) -> Option<String> {
    for tab in &app.tabs {
        if let TabKind::Note(note) = &tab.kind
            && note.path == path
        {
            return Some(note.text.clone());
        }
    }
    app.vault.as_ref()?.read_text(path).ok()
}

fn setup(app: &App) -> PageSetup {
    PageSetup {
        size: app.settings.pdf_size.clone(),
        landscape: app.settings.pdf_landscape,
        title: app.settings.pdf_title,
        format_code: app.settings.pdf_format_code,
    }
}

fn build_html(app: &App, path: &str) -> Result<String, String> {
    let vault = app.vault.as_ref().ok_or(t("export.no_vault"))?;
    let text = current_text(app, path).ok_or(t("export.read_failed"))?;
    let styles = app.export.as_ref().map(|e| e.styles.clone()).unwrap_or_default();
    let style = styles
        .iter()
        .find(|s| s.id == app.settings.pdf_style)
        .or_else(|| styles.first())
        .cloned()
        .ok_or(t("export.no_style"))?;
    Ok(pdf::document(vault, path, &text, &pdf::style_css(&style), &setup(app)))
}

fn preview(app: &mut App) {
    let Some(path) = app.export.as_ref().map(|e| e.path.clone()) else {
        return;
    };
    match build_html(app, &path) {
        Ok(html) => {
            let file = std::env::temp_dir().join(format!(
                "sooth-previa-{}.html",
                sooth_vault::stem_of(&path).replace(['/', ' '], "-")
            ));
            match std::fs::write(&file, html) {
                Ok(()) => crate::media::open_external(&file),
                Err(e) => app.error(tf("export.preview_failed", &[("error", &e)])),
            }
        }
        Err(e) => app.error(e),
    }
}

fn start(app: &mut App) {
    let Some(path) = app.export.as_ref().map(|e| e.path.clone()) else {
        return;
    };
    let name = format!("{}.pdf", sooth_vault::stem_of(&path));
    let directory = Some(PathBuf::from(&app.settings.pdf_dir))
        .filter(|d| !app.settings.pdf_dir.is_empty() && d.is_dir())
        .or_else(|| app.vault.as_ref().map(|v| v.abs(sooth_vault::parent_of(&path))));
    let mut dialog = rfd::FileDialog::new()
        .set_title(t("export.save_pdf"))
        .set_file_name(&name)
        .add_filter("PDF", &["pdf"]);
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }
    let Some(mut output) = dialog.save_file() else {
        return;
    };
    if output.extension().is_none_or(|e| !e.eq_ignore_ascii_case("pdf")) {
        output.set_extension("pdf");
    }
    if let Some(parent) = output.parent() {
        app.settings.pdf_dir = parent.to_string_lossy().to_string();
        app.save_settings();
    }
    let html = match build_html(app, &path) {
        Ok(html) => html,
        Err(e) => {
            if let Some(state) = app.export.as_mut() {
                state.error = Some(e);
            }
            return;
        }
    };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = pdf::print(&html, &output).map(|_| output);
        let _ = tx.send(result);
    });
    if let Some(state) = app.export.as_mut() {
        state.error = None;
        state.running = Some(rx);
    }
}

pub fn poll(app: &mut App) {
    let result = app
        .export
        .as_ref()
        .and_then(|e| e.running.as_ref())
        .and_then(|rx| rx.try_recv().ok());
    let Some(result) = result else {
        return;
    };
    match result {
        Ok(output) => {
            app.export = None;
            let name = output
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            app.notify(tf("export.saved", &[("name", &name)]));
            if app.settings.pdf_open {
                crate::media::open_external(&output);
            }
        }
        Err(e) => {
            if let Some(state) = app.export.as_mut() {
                state.running = None;
                state.error = Some(e);
            }
        }
    }
}

fn style_row(ui: &mut Ui, style: &Style, selected: bool) -> bool {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 8, palette.accent_soft);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 8, palette.fill);
    }
    let icon = if selected { icons::CHECK_CIRCLE } else { icons::CIRCLE };
    ui.painter().text(
        egui::pos2(rect.min.x + 16.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        if selected {
            theme::icon_fill(15.0)
        } else {
            theme::regular(15.0)
        },
        if selected {
            palette.accent
        } else {
            palette.text_tertiary
        },
    );
    ui.painter().text(
        egui::pos2(rect.min.x + 32.0, rect.center().y - 7.0),
        egui::Align2::LEFT_CENTER,
        &style.name,
        theme::medium(13.0),
        palette.text,
    );
    ui.painter().text(
        egui::pos2(rect.min.x + 32.0, rect.center().y + 8.0),
        egui::Align2::LEFT_CENTER,
        &style.origin,
        theme::regular(11.0),
        palette.text_tertiary,
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(path) = &style.path {
        response.on_hover_text(path.to_string_lossy()).clicked()
    } else {
        response.clicked()
    }
}

fn new_style(app: &mut App) {
    let dir = pdf::styles_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        app.error(tf("export.styles_dir_failed", &[("error", &e)]));
        return;
    }
    let mut index = 1;
    let path = loop {
        let candidate = dir.join(if index == 1 {
            "meu-estilo.css".to_string()
        } else {
            format!("meu-estilo-{index}.css")
        });
        if !candidate.exists() {
            break candidate;
        }
        index += 1;
    };
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    match std::fs::write(&path, pdf::new_style_template(&name)) {
        Ok(()) => {
            crate::media::open_external(&path);
            let root = app.vault.as_ref().map(|v| v.root.clone());
            if let Some(state) = app.export.as_mut() {
                state.styles = pdf::list_styles(root.as_deref());
            }
            app.settings.pdf_style = format!("sooth:{name}");
            app.save_settings();
        }
        Err(e) => app.error(tf("export.style_failed", &[("error", &e)])),
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(state) = app.export.as_ref() else {
        return;
    };
    let palette = Palette::of(ctx);
    let running = state.running.is_some();
    let styles = state.styles.clone();
    let error = state.error.clone();
    let title = sooth_vault::stem_of(&state.path).to_string();
    let mut close = false;
    let mut export = false;
    let mut show_preview = false;
    let mut create = false;
    let mut reload = false;
    let mut changed = false;
    let modal = egui::Modal::new(Id::unique("export-pdf"))
        .backdrop_color(palette.backdrop)
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, palette.rim))
                .shadow(palette.card_shadow())
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(460.0);
                    ui.label(
                        RichText::new(t("export.title"))
                            .font(theme::bold(18.0))
                            .color(palette.text),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&title)
                                .font(theme::regular(12.5))
                                .color(palette.text_secondary),
                        )
                        .truncate(),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        widgets::section_title(ui, t("export.style"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button_ex(
                                ui,
                                icons::ARROW_CLOCKWISE,
                                t("export.reload_styles"),
                                22.0,
                                None,
                            )
                            .clicked()
                            {
                                reload = true;
                            }
                            if widgets::icon_button_ex(ui, icons::FOLDER_OPEN, t("export.open_styles_dir"), 22.0, None)
                                .clicked()
                            {
                                let dir = pdf::styles_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                crate::media::open_external(&dir);
                            }
                            if widgets::icon_button_ex(ui, icons::PLUS, t("export.new_style"), 22.0, None).clicked() {
                                create = true;
                            }
                        });
                    });
                    Frame::new()
                        .fill(palette.well)
                        .corner_radius(10)
                        .inner_margin(Margin::same(4))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                let current = app.settings.pdf_style.clone();
                                let selected = styles.iter().position(|s| s.id == current).unwrap_or(0);
                                for (index, style) in styles.iter().enumerate() {
                                    if style_row(ui, style, index == selected) {
                                        app.settings.pdf_style = style.id.clone();
                                        changed = true;
                                    }
                                }
                            });
                        });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t("export.styles_hint"))
                            .font(theme::regular(11.0))
                            .color(palette.text_tertiary),
                    );
                    ui.add_space(12.0);
                    widgets::section_title(ui, t("export.page"));
                    widgets::group(ui, |ui| {
                        widgets::form_row(ui, t("export.size"), "", |ui| {
                            let size = app.settings.pdf_size.clone();
                            let mut value = size.as_str();
                            if widgets::segmented(
                                ui,
                                "pdf-size",
                                &mut value,
                                &[
                                    ("A4", "A4"),
                                    ("Letter", t("export.size_letter")),
                                    ("A3", "A3"),
                                    ("A5", "A5"),
                                ],
                            ) {
                                app.settings.pdf_size = value.to_string();
                                changed = true;
                            }
                        });
                        widgets::separator(ui);
                        widgets::form_row(ui, t("export.landscape"), "", |ui| {
                            changed |= widgets::toggle(ui, &mut app.settings.pdf_landscape).changed();
                        });
                        widgets::separator(ui);
                        widgets::form_row(ui, t("export.include_title"), t("export.include_title_hint"), |ui| {
                            changed |= widgets::toggle(ui, &mut app.settings.pdf_title).changed();
                        });
                        widgets::separator(ui);
                        widgets::form_row(ui, t("export.format_code"), t("export.format_code_hint"), |ui| {
                            changed |= widgets::toggle(ui, &mut app.settings.pdf_format_code).changed();
                        });
                        widgets::separator(ui);
                        widgets::form_row(ui, t("export.open_after_save"), "", |ui| {
                            changed |= widgets::toggle(ui, &mut app.settings.pdf_open).changed();
                        });
                    });
                    if pdf::browser().is_none() {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(t("export.browser_missing"))
                                    .font(theme::regular(12.0))
                                    .color(palette.orange),
                            )
                            .wrap(),
                        );
                    }
                    if let Some(error) = &error {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(RichText::new(error).font(theme::regular(12.0)).color(palette.red)).wrap(),
                        );
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if widgets::Button::plain(t("export.preview"))
                            .icon(icons::EYE)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            show_preview = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if running {
                                ui.add(egui::Spinner::new().size(16.0));
                                ui.label(
                                    RichText::new(t("export.generating"))
                                        .font(theme::regular(12.5))
                                        .color(palette.text_secondary),
                                );
                            } else {
                                if widgets::Button::primary(t("export.save_pdf"))
                                    .icon(icons::DOWNLOAD_SIMPLE)
                                    .enabled(pdf::browser().is_some())
                                    .show(ui)
                                    .clicked()
                                {
                                    export = true;
                                }
                                if widgets::Button::new(t("export.cancel")).show(ui).clicked() {
                                    close = true;
                                }
                            }
                        });
                    });
                });
        });
    if modal.should_close() && !running {
        close = true;
    }
    if changed {
        app.save_settings();
    }
    if reload {
        let root = app.vault.as_ref().map(|v| v.root.clone());
        if let Some(state) = app.export.as_mut() {
            state.styles = pdf::list_styles(root.as_deref());
        }
    }
    if create {
        new_style(app);
    }
    if show_preview {
        preview(app);
    }
    if export {
        start(app);
    }
    if close {
        app.export = None;
    }
}
