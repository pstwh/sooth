use egui::{Align, Frame, Id, Key, Layout, Margin, RichText};
use sooth_api::theme::{self, Palette};
use sooth_api::widgets::{self, Button};

use crate::app::App;
use crate::i18n::{t, tf, tn};

pub enum Dialog {
    ConfirmDelete(String),
    ConfirmDeleteRecording(String),
    OrganizeNotes(Vec<(String, String)>),
    Rename {
        path: String,
        name: String,
    },
    NewFolder {
        parent: Option<String>,
        name: String,
    },
    CreateVault {
        parent: String,
        name: String,
    },
    CloneVault {
        url: String,
        parent: String,
        name: String,
        running: bool,
    },
}

fn sheet<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> (Option<R>, bool) {
    let palette = Palette::of(ctx);
    let mut inner = None;
    let modal = egui::Modal::new(Id::unique(id))
        .backdrop_color(palette.backdrop)
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .corner_radius(14)
                .inner_margin(Margin::same(20))
                .shadow(palette.sheet_shadow())
                .show(ui, |ui| {
                    ui.set_width(width);
                    inner = Some(add(ui));
                });
        });
    (inner, modal.should_close())
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(dialog) = app.dialog.take() else {
        return;
    };
    let palette = Palette::of(ctx);
    let enter = ctx.input(|i| i.key_pressed(Key::Enter));
    let next = match dialog {
        Dialog::ConfirmDelete(path) => {
            let mut answer = None;
            let (_, close) = sheet(ctx, "confirm-delete", 360.0, |ui| {
                ui.label(
                    RichText::new(tf("dialogs.delete_title", &[("name", &sooth_vault::name_of(&path))]))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.label(
                    RichText::new(t("dialogs.delete_hint"))
                        .font(theme::regular(12.5))
                        .color(palette.text_secondary),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.delete"))
                        .tint(palette.red)
                        .show(ui)
                        .clicked()
                        || enter
                    {
                        answer = Some(true);
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    app.delete(&path);
                    None
                }
                Some(false) => None,
                None if close => None,
                None => Some(Dialog::ConfirmDelete(path)),
            }
        }
        Dialog::ConfirmDeleteRecording(id) => {
            let mut answer = None;
            let (_, close) = sheet(ctx, "confirm-delete-recording", 380.0, |ui| {
                ui.label(
                    RichText::new(t("dialogs.delete_recording_title"))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.label(
                    RichText::new(t("dialogs.delete_recording_hint"))
                        .font(theme::regular(12.5))
                        .color(palette.text_secondary),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.delete"))
                        .tint(palette.red)
                        .show(ui)
                        .clicked()
                        || enter
                    {
                        answer = Some(true);
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    app.trash_recording(&id);
                    None
                }
                Some(false) => None,
                None if close => None,
                None => Some(Dialog::ConfirmDeleteRecording(id)),
            }
        }
        Dialog::OrganizeNotes(plan) => {
            let mut answer = None;
            let (_, close) = sheet(ctx, "organize-notes", 520.0, |ui| {
                ui.label(
                    RichText::new(tn("dialogs.organize_title", plan.len() as u64, &[]))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.label(
                    RichText::new(t("dialogs.organize_hint"))
                        .font(theme::regular(12.5))
                        .color(palette.text_secondary),
                );
                ui.add_space(8.0);
                for (from, to) in plan.iter().take(6) {
                    ui.label(
                        RichText::new(format!("{from}  →  {}", sooth_vault::parent_of(to)))
                            .font(theme::mono(11.5))
                            .color(palette.text_secondary),
                    );
                }
                if plan.len() > 6 {
                    ui.label(
                        RichText::new(tf("dialogs.organize_more", &[("count", &(plan.len() - 6))]))
                            .font(theme::regular(12.0))
                            .color(palette.text_tertiary),
                    );
                }
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.organize")).show(ui).clicked() || enter {
                        answer = Some(true);
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => {
                    app.organize_dated_notes(plan);
                    None
                }
                Some(false) => None,
                None if close => None,
                None => Some(Dialog::OrganizeNotes(plan)),
            }
        }
        Dialog::Rename { path, mut name } => {
            let mut submit = false;
            let mut cancel = false;
            let is_folder = app.vault.as_ref().is_some_and(|v| v.is_folder(&path));
            let (_, close) = sheet(ctx, "rename", 400.0, |ui| {
                ui.label(
                    RichText::new(t("dialogs.rename_title"))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.add_space(8.0);
                let response = widgets::text_field(ui, "rename-field", &mut name, t("dialogs.name"), 400.0);
                if !response.has_focus() && !response.lost_focus() {
                    response.request_focus();
                }
                if response.lost_focus() && enter {
                    submit = true;
                }
                ui.add_space(6.0);
                let always = app.vault.as_ref().is_some_and(|v| v.app.always_update_links);
                ui.label(
                    RichText::new(if always {
                        t("dialogs.rename_links_updated")
                    } else {
                        t("dialogs.rename_links_off")
                    })
                    .font(theme::regular(11.5))
                    .color(palette.text_tertiary),
                );
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.rename")).show(ui).clicked() {
                        submit = true;
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        cancel = true;
                    }
                });
            });
            if submit {
                let clean = name.trim().replace(['\\', ':', '|', '#', '^', '[', ']'], "-");
                if !clean.is_empty() {
                    let original = sooth_vault::name_of(&path);
                    let file_name = if is_folder || clean.contains('.') && !original.ends_with(".md") {
                        clean.clone()
                    } else if original.ends_with(".md") {
                        format!("{clean}.md")
                    } else {
                        let ext = original.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
                        if ext.is_empty() {
                            clean.clone()
                        } else {
                            format!("{clean}.{ext}")
                        }
                    };
                    let to = sooth_vault::join(sooth_vault::parent_of(&path), &file_name);
                    app.rename(&path, &to);
                }
                None
            } else if cancel || close {
                None
            } else {
                Some(Dialog::Rename { path, name })
            }
        }
        Dialog::NewFolder { parent, mut name } => {
            let mut submit = false;
            let mut cancel = false;
            let (_, close) = sheet(ctx, "new-folder", 380.0, |ui| {
                ui.label(
                    RichText::new(t("dialogs.new_folder_title"))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                if let Some(parent) = parent.as_ref().filter(|p| !p.is_empty()) {
                    ui.label(
                        RichText::new(tf("dialogs.new_folder_in", &[("parent", parent)]))
                            .font(theme::regular(12.0))
                            .color(palette.text_secondary),
                    );
                }
                ui.add_space(8.0);
                let response = widgets::text_field(ui, "folder-field", &mut name, t("dialogs.folder_name"), 380.0);
                if !response.has_focus() && !response.lost_focus() {
                    response.request_focus();
                }
                if response.lost_focus() && enter {
                    submit = true;
                }
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.create")).show(ui).clicked() {
                        submit = true;
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        cancel = true;
                    }
                });
            });
            if submit {
                let parent_path = parent.clone().unwrap_or_default();
                if let Some(vault) = &mut app.vault {
                    match vault.create_folder(&parent_path, name.trim()) {
                        Ok(folder) => {
                            if !parent_path.is_empty() {
                                app.explorer.expanded.insert(parent_path);
                            }
                            app.explorer.selected = Some(folder);
                        }
                        Err(err) => app.error(err.to_string()),
                    }
                }
                None
            } else if cancel || close {
                None
            } else {
                Some(Dialog::NewFolder { parent, name })
            }
        }
        Dialog::CreateVault { mut parent, mut name } => {
            let mut submit = false;
            let mut cancel = false;
            let (_, close) = sheet(ctx, "create-vault", 440.0, |ui| {
                ui.label(
                    RichText::new(t("dialogs.create_vault_title"))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.add_space(8.0);
                widgets::text_field(ui, "vault-name", &mut name, t("dialogs.vault_name"), 440.0);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    widgets::text_field(ui, "vault-parent", &mut parent, t("dialogs.create_in"), 330.0);
                    if Button::new(t("dialogs.choose")).small().show(ui).clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        parent = folder.to_string_lossy().to_string();
                    }
                });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if Button::primary(t("dialogs.create")).show(ui).clicked() {
                        submit = true;
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        cancel = true;
                    }
                });
            });
            if submit && !name.trim().is_empty() {
                let root = std::path::Path::new(&parent).join(name.trim());
                match std::fs::create_dir_all(root.join(".obsidian")) {
                    Ok(()) => {
                        let _ = std::fs::write(root.join(".obsidian").join("app.json"), "{}");
                        let _ = std::fs::write(
                            root.join(format!("{}.md", t("content.welcome_note"))),
                            format!("# {}\n\n{}\n", t("content.welcome_title"), t("content.welcome_body")),
                        );
                        app.open_vault(root);
                    }
                    Err(err) => app.error(err.to_string()),
                }
                None
            } else if cancel || close {
                None
            } else {
                Some(Dialog::CreateVault { parent, name })
            }
        }
        Dialog::CloneVault {
            mut url,
            mut parent,
            mut name,
            running,
        } => {
            let mut submit = false;
            let mut cancel = false;
            let (_, close) = sheet(ctx, "clone-vault", 480.0, |ui| {
                ui.label(
                    RichText::new(t("dialogs.clone_vault_title"))
                        .font(theme::semibold(15.0))
                        .color(palette.text),
                );
                ui.label(
                    RichText::new(t("dialogs.clone_vault_hint"))
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
                ui.add_space(8.0);
                widgets::text_field(ui, "clone-url", &mut url, t("dialogs.clone_url_placeholder"), 480.0);
                ui.add_space(6.0);
                if name.is_empty() {
                    name = url
                        .trim_end_matches('/')
                        .rsplit(['/', ':'])
                        .next()
                        .unwrap_or("")
                        .trim_end_matches(".git")
                        .to_string();
                }
                widgets::text_field(ui, "clone-name", &mut name, t("dialogs.folder_name"), 480.0);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    widgets::text_field(ui, "clone-parent", &mut parent, t("dialogs.clone_in"), 370.0);
                    if Button::new(t("dialogs.choose")).small().show(ui).clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        parent = folder.to_string_lossy().to_string();
                    }
                });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if running {
                        ui.add(egui::Spinner::new());
                    } else if Button::primary(t("dialogs.clone")).show(ui).clicked() {
                        submit = true;
                    }
                    if Button::new(t("dialogs.cancel")).show(ui).clicked() {
                        cancel = true;
                    }
                });
            });
            if submit && !url.trim().is_empty() && !name.trim().is_empty() {
                let target = std::path::Path::new(&parent).join(name.trim());
                let token = app.settings.github_token.clone();
                let events = app.events.clone();
                let url_value = url.trim().to_string();
                std::thread::spawn(move || {
                    let result = sooth_sync::Git::clone_into(&url_value, &target, &token).map(|_| target);
                    events.send(crate::services::AppEvent::Cloned(result));
                });
                Some(Dialog::CloneVault {
                    url,
                    parent,
                    name,
                    running: true,
                })
            } else if cancel || (close && !running) {
                None
            } else {
                Some(Dialog::CloneVault {
                    url,
                    parent,
                    name,
                    running,
                })
            }
        }
    };
    if app.dialog.is_none() {
        app.dialog = next;
    }
}
