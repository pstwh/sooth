use egui::{Align, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Ui};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::FileKind;

use crate::app::App;
use crate::views::center::page_header;
use crate::views::dialogs::Dialog;

fn size_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} KB", bytes / 1024)
    }
}

fn transcribed(vault: &sooth_vault::Vault, audio: &str) -> bool {
    let name = sooth_vault::name_of(audio);
    vault.backlinks_of(audio).iter().any(|b| {
        vault
            .notes
            .get(&b.source)
            .is_some_and(|n| n.content.contains("[!transcript]") && n.content.contains(name))
    })
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let filter_id = ui.scope_id().with("recordings-filter");
    let mut filter = ui.data(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Gravações",
            "Áudios do cofre. As gravações entram na nota aberta ou viram uma nota de reunião.",
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.recording.is_idle() {
                if widgets::Button::new("Gravar")
                    .icon(icons::RECORD)
                    .icon_color(palette.red)
                    .show(ui)
                    .clicked()
                {
                    app.update_destination();
                    let result = app.recording.start_manual();
                    app.recording_action(result);
                }
            } else if widgets::Button::primary("Parar")
                .icon(icons::STOP)
                .tint(palette.red)
                .show(ui)
                .clicked()
            {
                let result = app.recording.stop();
                app.recording_action(result);
            }
        });
    });
    ui.add_space(10.0);
    let Some(vault) = &app.vault else {
        return;
    };
    let mut audios: Vec<(String, Option<std::time::SystemTime>, u64)> = vault
        .files
        .iter()
        .filter(|(path, entry)| entry.kind == FileKind::Audio && path.to_lowercase().contains(&filter.to_lowercase()))
        .map(|(path, entry)| (path.clone(), entry.modified, entry.size))
        .collect();
    audios.sort_by_key(|a| std::cmp::Reverse(a.1));
    let pending: Vec<String> = audios
        .iter()
        .filter(|(path, _, _)| crate::media::is_opus(&vault.abs(path)) && !transcribed(vault, path))
        .map(|(p, _, _)| p.clone())
        .collect();
    ui.horizontal(|ui| {
        widgets::search_field(ui, "recordings-search", &mut filter, "Filtrar gravações", 260.0);
        ui.label(
            RichText::new(format!(
                "{} gravações · {} sem transcrição",
                audios.len(),
                pending.len()
            ))
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !pending.is_empty()
                && widgets::Button::new("Transcrever pendentes")
                    .icon(icons::TEXT_ALIGN_LEFT)
                    .small()
                    .show(ui)
                    .clicked()
            {
                for audio in pending.clone() {
                    app.transcribe(&audio);
                }
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(filter_id, filter));
    ui.add_space(8.0);
    let status = app.transcription.status();
    let Some(vault) = &app.vault else {
        return;
    };
    let mut transcribe = None;
    let mut open = None;
    let mut delete = None;
    ScrollArea::vertical()
        .id_salt("recordings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if audios.is_empty() {
                widgets::empty_state(
                    ui,
                    icons::WAVEFORM,
                    "Nenhuma gravação",
                    "Use o botão Gravar ou ligue a gravação automática em Ajustes.",
                );
            }
            for (path, modified, size) in &audios {
                let abs = vault.abs(path);
                let notes: Vec<String> = {
                    let mut list: Vec<String> = vault.backlinks_of(path).iter().map(|b| b.source.clone()).collect();
                    list.dedup();
                    list
                };
                let done = transcribed(vault, path);
                let busy = status.current.as_deref() == Some(path.as_str()) || status.pending.contains(path);
                Frame::new()
                    .fill(palette.well)
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::containers::Sides::new().shrink_left().truncate().show(
                            ui,
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sooth_vault::name_of(path))
                                            .font(theme::semibold(13.5))
                                            .color(palette.text),
                                    )
                                    .truncate(),
                                );
                            },
                            |ui| {
                                if widgets::icon_button(ui, icons::TRASH, "Apagar").clicked() {
                                    delete = Some(path.clone());
                                }
                                if busy {
                                    ui.add(egui::Spinner::new().size(14.0));
                                } else if crate::media::is_opus(&abs)
                                    && widgets::Button::new(if done { "Transcrever de novo" } else { "Transcrever" })
                                        .icon(icons::TEXT_ALIGN_LEFT)
                                        .small()
                                        .show(ui)
                                        .clicked()
                                {
                                    transcribe = Some(path.clone());
                                }
                                if done {
                                    widgets::chip(ui, "transcrita", palette.green, palette.soft(palette.green));
                                }
                                ui.label(
                                    RichText::new(size_label(*size))
                                        .font(theme::mono(11.5))
                                        .color(palette.text_tertiary),
                                );
                                if let Some(modified) = modified {
                                    let date: chrono::DateTime<chrono::Local> = (*modified).into();
                                    ui.label(
                                        RichText::new(date.format("%d/%m/%Y %H:%M").to_string())
                                            .font(theme::mono(11.5))
                                            .color(palette.text_tertiary),
                                    );
                                }
                            },
                        );
                        ui.add_space(4.0);
                        let width = ui.available_width();
                        app.media.audio_widget(ui, path, &abs, width);
                        if !notes.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(icons::LINK)
                                        .font(theme::regular(12.0))
                                        .color(palette.text_tertiary),
                                );
                                for note in &notes {
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(sooth_vault::stem_of(note))
                                                    .font(theme::regular(12.5))
                                                    .color(palette.accent),
                                            )
                                            .sense(Sense::click()),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        open = Some(note.clone());
                                    }
                                }
                            });
                        }
                    });
                ui.add_space(8.0);
            }
        });
    if let Some(path) = transcribe {
        app.transcribe(&path);
    }
    if let Some(path) = open {
        app.open_path(&path, false);
    }
    if let Some(path) = delete {
        app.dialog = Some(Dialog::ConfirmDelete(path));
    }
}
