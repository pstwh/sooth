use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use egui::{Align, Frame, Id, Layout, Margin, RichText, Stroke};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::services::legacy_import::{self as kb, Imported, KbData};
use crate::views::recordings::size_label;

enum Message {
    Recording(Box<Imported>),
    Failed(String),
    Done,
}

pub struct ImportState {
    path: String,
    data: Option<KbData>,
    imported: std::collections::HashSet<String>,
    loading: Option<Receiver<Result<KbData, String>>>,
    running: Option<Receiver<Message>>,
    copy_media: bool,
    import_cards: bool,
    total: usize,
    done: usize,
    failures: Vec<String>,
    error: Option<String>,
    finished: bool,
}

impl ImportState {
    fn load(&mut self) {
        let path = PathBuf::from(self.path.trim());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(kb::read(&path));
        });
        self.loading = Some(rx);
        self.data = None;
        self.error = None;
        self.imported = kb::already_imported();
    }

    fn pending(&self) -> Vec<&kb::KbRecording> {
        self.data
            .as_ref()
            .map(|d| {
                d.recordings
                    .iter()
                    .filter(|r| !self.imported.contains(kb::import_key(&r.source())))
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub fn open(app: &mut App) {
    if app.vault.is_none() {
        app.error("Abra um cofre antes de importar.");
        return;
    }
    let path = kb::candidates()
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let mut state = ImportState {
        path,
        data: None,
        imported: Default::default(),
        loading: None,
        running: None,
        copy_media: false,
        import_cards: true,
        total: 0,
        done: 0,
        failures: Vec::new(),
        error: None,
        finished: false,
    };
    if !state.path.is_empty() {
        state.load();
    }
    app.import = Some(state);
}

fn start(app: &mut App) {
    let Some(root) = app.vault.as_ref().map(|v| v.root.clone()) else {
        return;
    };
    let Some(state) = app.import.as_mut() else {
        return;
    };
    let pending: Vec<kb::KbRecording> = state.pending().into_iter().cloned().collect();
    let cards = state.import_cards.then(|| state.data.clone()).flatten();
    state.total = pending.len();
    state.done = 0;
    state.failures.clear();
    state.finished = false;
    let copy_media = state.copy_media;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for recording in pending {
            let message = match kb::import_recording(&recording, &root, copy_media) {
                Ok(imported) => Message::Recording(Box::new(imported)),
                Err(err) => Message::Failed(format!("gravação {}: {err}", recording.id)),
            };
            if tx.send(message).is_err() {
                return;
            }
        }
        let _ = tx.send(Message::Done);
    });
    state.running = Some(rx);
    if let Some(data) = cards {
        crate::views::import::import_cards(app, &data);
    }
}

pub fn import_cards(app: &mut App, data: &KbData) {
    match crate::services::kanban_board::import_legacy(app, data) {
        Ok(Some(message)) => app.notify(message),
        Ok(None) => {}
        Err(err) => app.error(err),
    }
}

pub fn poll(app: &mut App) {
    let Some(state) = app.import.as_mut() else {
        return;
    };
    if let Some(rx) = &state.loading
        && let Ok(result) = rx.try_recv()
    {
        state.loading = None;
        match result {
            Ok(data) => state.data = Some(data),
            Err(err) => state.error = Some(err),
        }
    }
    let mut created: Vec<Imported> = Vec::new();
    let mut done = false;
    if let Some(rx) = &state.running {
        while let Ok(message) = rx.try_recv() {
            match message {
                Message::Recording(imported) => created.push(*imported),
                Message::Failed(err) => {
                    state.done += 1;
                    state.failures.push(err);
                }
                Message::Done => done = true,
            }
        }
    }
    if done {
        state.running = None;
        state.finished = true;
    }
    if created.is_empty() && !done {
        return;
    }
    let meetings = app.meetings_folder();
    for mut imported in created {
        let folder = match imported.session.started() {
            Some(started) => sooth_vault::dated_folder(&meetings, started.date_naive()),
            None => sooth_vault::normalize(&meetings),
        };
        let result = app
            .vault
            .as_mut()
            .map(|v| v.create_note(&folder, &imported.stem, &imported.content));
        match result {
            Some(Ok(note)) => {
                imported.session.note = Some(note);
                let _ = sooth_recordings::save(&imported.session);
            }
            Some(Err(err)) => {
                if let Some(state) = app.import.as_mut() {
                    state.failures.push(err.to_string());
                }
            }
            None => {}
        }
        if let Some(state) = app.import.as_mut() {
            state.done += 1;
            if let Some(source) = &imported.session.source {
                state.imported.insert(kb::import_key(source).to_string());
            }
        }
    }
    app.invalidate_sessions();
    if done && let Some(state) = app.import.as_ref() {
        let ok = state.done.saturating_sub(state.failures.len());
        app.notify(match ok {
            0 => "Nenhuma gravação nova na aplicação legada".to_string(),
            1 => "1 gravação importada da aplicação legada".to_string(),
            n => format!("{n} gravações importadas da aplicação legada"),
        });
    }
}

fn stat(ui: &mut egui::Ui, value: String, label: &str) {
    let palette = Palette::of(ui.ctx());
    ui.vertical(|ui| {
        ui.label(RichText::new(value).font(theme::bold(18.0)).color(palette.text));
        ui.label(
            RichText::new(label)
                .font(theme::regular(11.5))
                .color(palette.text_secondary),
        );
    });
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(state) = app.import.as_mut() else {
        return;
    };
    let palette = Palette::of(ctx);
    let mut close = false;
    let mut go = false;
    let mut pick = false;
    let mut reload = false;
    let loading = state.loading.is_some();
    let running = state.running.is_some();
    let mut copy_media = state.copy_media;
    let mut import_cards = state.import_cards;
    let modal = egui::Modal::new(Id::unique("import-legacy"))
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
                    ui.set_width(520.0);
                    ui.label(
                        RichText::new("Importar da aplicação legada")
                            .font(theme::bold(18.0))
                            .color(palette.text),
                    );
                    ui.label(
                        RichText::new(
                            "Cada gravação vira uma nota de reunião com a transcrição. O banco da aplicação legada \
                             é lido a partir de uma cópia e nunca é alterado.",
                        )
                        .font(theme::regular(12.5))
                        .color(palette.text_secondary),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let response = widgets::text_field(ui, "kb-db", &mut state.path, "arquivo .db", 380.0);
                        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            reload = true;
                        }
                        if widgets::Button::new("Escolher…").small().show(ui).clicked() {
                            pick = true;
                        }
                    });
                    ui.add_space(12.0);
                    if loading {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(RichText::new("Lendo o banco…").color(palette.text_secondary));
                        });
                    }
                    if let Some(err) = &state.error {
                        ui.label(RichText::new(err).font(theme::regular(12.5)).color(palette.red));
                    }
                    if state.data.is_none() && !loading && state.error.is_none() {
                        ui.label(
                            RichText::new(
                                "Nenhum banco encontrado. Indique o arquivo .db da aplicação legada.",
                            )
                            .color(palette.text_secondary),
                        );
                    }
                    let pending = state.pending();
                    if let Some(data) = &state.data {
                        let here = pending.iter().filter(|r| r.audio_available()).count();
                        let screens: usize = pending.iter().map(|r| r.frames.len()).sum();
                        let transcribed = pending.iter().filter(|r| r.transcript.is_some()).count();
                        let bytes: u64 = pending.iter().map(|r| r.media_bytes()).sum();
                        Frame::new()
                            .fill(palette.well)
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 26.0;
                                    stat(ui, pending.len().to_string(), "gravações novas");
                                    stat(ui, transcribed.to_string(), "transcritas");
                                    stat(ui, screens.to_string(), "telas");
                                    stat(ui, data.cards.iter().filter(|c| !c.archived).count().to_string(), "cards");
                                });
                                let skipped = data.recordings.len() - pending.len();
                                let mut details = Vec::new();
                                if skipped > 0 {
                                    details.push(format!("{skipped} já importadas"));
                                }
                                if here < pending.len() {
                                    details.push(format!(
                                        "{} sem áudio neste computador (a transcrição vem mesmo assim)",
                                        pending.len() - here
                                    ));
                                }
                                if !details.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(details.join(" · "))
                                            .font(theme::regular(11.5))
                                            .color(palette.text_tertiary),
                                    );
                                }
                            });
                        ui.add_space(10.0);
                        widgets::form_row(
                            ui,
                            "Copiar áudio e telas",
                            &format!(
                                "{} para a pasta de gravações do sooth. Desligado, aponta para os arquivos da aplicação legada",
                                size_label(bytes)
                            ),
                            |ui| {
                                widgets::toggle(ui, &mut copy_media);
                            },
                        );
                        widgets::form_row(
                            ui,
                            "Importar os cards",
                            "Quadro, histórico e tempo de cada card viram um quadro kanban no cofre",
                            |ui| {
                                widgets::toggle(ui, &mut import_cards);
                            },
                        );
                    }
                    if running || state.finished {
                        ui.add_space(10.0);
                        let fraction = if state.total == 0 { 1.0 } else { state.done as f32 / state.total as f32 };
                        ui.horizontal(|ui| {
                            let width = ui.available_width() - 90.0;
                            widgets::progress_bar(ui, fraction, palette.accent, width);
                            ui.label(
                                RichText::new(format!("{} / {}", state.done, state.total))
                                    .font(theme::mono(12.0))
                                    .color(palette.text_secondary),
                            );
                        });
                        for failure in state.failures.iter().take(4) {
                            ui.label(RichText::new(failure).font(theme::regular(11.5)).color(palette.orange));
                        }
                    }
                    ui.add_space(16.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if state.finished {
                            if widgets::Button::primary("Concluir").show(ui).clicked() {
                                close = true;
                            }
                            return;
                        }
                        let can = state.data.is_some() && !running && !loading;
                        let label = if pending.is_empty() { "Nada novo" } else { "Importar" };
                        if widgets::Button::primary(label)
                            .icon(icons::DOWNLOAD_SIMPLE)
                            .enabled(can && (!pending.is_empty() || import_cards))
                            .show(ui)
                            .clicked()
                        {
                            go = true;
                        }
                        if !running && widgets::Button::new("Cancelar").show(ui).clicked() {
                            close = true;
                        }
                        if running {
                            ui.add(egui::Spinner::new().size(14.0));
                        }
                    });
                });
        });
    if let Some(state) = app.import.as_mut() {
        state.copy_media = copy_media;
        state.import_cards = import_cards;
    }
    if modal.should_close() && !running {
        close = true;
    }
    if pick
        && let Some(file) = rfd::FileDialog::new()
            .add_filter("Banco de dados", &["db"])
            .set_directory(
                kb::candidates()
                    .first()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_default(),
            )
            .pick_file()
        && let Some(state) = app.import.as_mut()
    {
        state.path = file.display().to_string();
        reload = true;
    }
    if reload && let Some(state) = app.import.as_mut() {
        state.load();
    }
    if go {
        start(app);
    }
    if close {
        app.import = None;
    }
}
