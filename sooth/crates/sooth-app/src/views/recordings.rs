use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{Align, CursorIcon, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Ui, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_recordings::Session;
use sooth_vault::{FileKind, Vault, parse};

use crate::app::App;
use crate::i18n::{t, tf, tn};
use crate::views::center::page_header;
use crate::views::dialogs::Dialog;
use crate::workspace::{Tab, TabKind};

const REFRESH: Duration = Duration::from_secs(10);
const ESTIMATED_ROW: f32 = 112.0;

pub fn size_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} KB", bytes / 1024)
    }
}

pub fn sizes_tooltip(audio: u64, frames: u64) -> String {
    if frames == 0 {
        tf("recordings.sizes_audio", &[("audio", &size_label(audio))])
    } else {
        tf(
            "recordings.sizes_audio_screens",
            &[("audio", &size_label(audio)), ("screens", &size_label(frames))],
        )
    }
}

pub fn copy_transcript(app: &mut App, ctx: &egui::Context, session: &Session) {
    match session.transcript_text().filter(|t| !t.trim().is_empty()) {
        Some(text) => {
            ctx.copy_text(text);
            app.notify(t("recordings.transcript_copied"));
        }
        None => app.error(t("recordings.transcript_unreadable")),
    }
}

pub fn duration_label(ms: u64) -> String {
    Session {
        duration_ms: ms,
        ..Default::default()
    }
    .duration_text()
}

pub fn url_of(id: &str) -> String {
    format!("{}{id}", sooth_recordings::LINK_PREFIX)
}

fn legacy_transcribed(vault: &Vault, audio: &str) -> bool {
    let name = sooth_vault::name_of(audio);
    vault.backlinks_of(audio).iter().any(|b| {
        vault
            .notes
            .get(&b.source)
            .is_some_and(|n| n.content.contains("[!transcript]") && n.content.contains(name))
    })
}

fn started_from_name(name: &str) -> Option<chrono::DateTime<chrono::Local>> {
    let digits: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 14 {
        return None;
    }
    let naive = chrono::NaiveDateTime::parse_from_str(&digits[..14], "%Y%m%d%H%M%S").ok()?;
    naive.and_local_timezone(chrono::Local).single()
}

fn audio_duration_ms(path: &std::path::Path) -> u64 {
    oggopus::OpusFileReader::open(path)
        .map(|r| (r.duration_seconds() * 1000.0) as u64)
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct RecordingRow {
    pub session: Session,
    pub audio: Option<PathBuf>,
    pub day: String,
    pub url: String,
    pub audio_bytes: u64,
    pub frame_bytes: u64,
    search: String,
}

struct Loaded {
    rows: Vec<RecordingRow>,
    bytes: u64,
}

#[derive(Default)]
pub struct RecordingsList {
    rows: Arc<Vec<RecordingRow>>,
    bytes: u64,
    vault: Option<PathBuf>,
    loaded_at: Option<Instant>,
    loading: Option<Receiver<Loaded>>,
    heights: HashMap<String, f32>,
}

fn load_rows(vault_root: &Path) -> Loaded {
    let mut bytes = 0;
    let rows = sooth_recordings::list_for(vault_root)
        .into_iter()
        .map(|session| {
            let (audio_bytes, frame_bytes) = session.media_sizes();
            bytes += audio_bytes + frame_bytes;
            RecordingRow {
                audio_bytes,
                frame_bytes,
                audio: session.main_audio(),
                day: session
                    .started()
                    .map(crate::views::recording::day_label)
                    .unwrap_or_default(),
                url: url_of(&session.id),
                search: format!(
                    "{}\n{}\n{}",
                    session.title.to_lowercase(),
                    session.id,
                    session.note.as_deref().unwrap_or_default().to_lowercase()
                ),
                session,
            }
        })
        .collect();
    Loaded { rows, bytes }
}

impl RecordingsList {
    pub fn poll(&mut self, vault_root: Option<&Path>, ctx: &egui::Context) {
        if let Some(receiver) = &self.loading {
            match receiver.try_recv() {
                Ok(loaded) => {
                    self.rows = Arc::new(loaded.rows);
                    self.bytes = loaded.bytes;
                    self.loading = None;
                }
                Err(TryRecvError::Disconnected) => self.loading = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(root) = vault_root else {
            return;
        };
        if self.vault.as_deref() != Some(root) {
            self.rows = Arc::default();
            self.bytes = 0;
            self.loading = None;
            self.loaded_at = None;
            self.vault = Some(root.to_path_buf());
        }
        let stale = self.loaded_at.is_none_or(|at| at.elapsed() > REFRESH);
        if stale && self.loading.is_none() {
            let (sender, receiver) = channel();
            let root = root.to_path_buf();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = sender.send(load_rows(&root));
                ctx.request_repaint();
            });
            self.loading = Some(receiver);
            self.loaded_at = Some(Instant::now());
        }
    }

    pub fn invalidate(&mut self) {
        self.loaded_at = None;
    }

    pub fn loaded(&self) -> bool {
        self.vault.is_some() && !(self.rows.is_empty() && self.loading.is_some())
    }

    fn remove(&mut self, id: &str) {
        Arc::make_mut(&mut self.rows).retain(|row| row.session.id != id);
    }
}

impl App {
    pub fn invalidate_sessions(&mut self) {
        self.recordings_list.invalidate();
        self.media.forget_sessions();
    }

    pub fn open_recording(&mut self, id: &str) {
        self.home = None;
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| matches!(&t.kind, TabKind::Recording(r) if r.id == id))
        {
            self.active = index;
            return;
        }
        let Some(session) = sooth_recordings::load(id) else {
            self.error(t("recordings.not_on_this_computer"));
            return;
        };
        let insert_at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(
            insert_at,
            Tab::new(TabKind::Recording(Box::new(
                crate::views::recording::RecordingTab::new(session),
            ))),
        );
        self.active = insert_at;
    }

    pub fn trash_recording(&mut self, id: &str) {
        match sooth_recordings::trash(id) {
            Ok(path) => {
                self.tabs
                    .retain(|t| !matches!(&t.kind, TabKind::Recording(r) if r.id == id));
                self.active = self.active.min(self.tabs.len().saturating_sub(1));
                if self.media.player.as_ref().is_some_and(|(key, _)| key == &url_of(id)) {
                    self.media.player = None;
                }
                self.recordings_list.remove(id);
                self.invalidate_sessions();
                self.notify(tf("recordings.moved_to_trash", &[("path", &path.display())]));
            }
            Err(err) => self.error(tf("recordings.delete_failed", &[("error", &err)])),
        }
    }

    pub fn move_recording_out(&mut self, audio: &str) -> Result<String, String> {
        let vault = self.vault.as_ref().ok_or(t("recordings.no_vault"))?;
        let abs = vault.abs(audio);
        if !abs.exists() {
            return Err(tf("recordings.file_missing", &[("path", &audio)]));
        }
        let name = sooth_vault::name_of(audio).to_string();
        let from_name = started_from_name(&name);
        let started = from_name
            .or_else(|| {
                std::fs::metadata(&abs)
                    .and_then(|m| m.modified())
                    .ok()
                    .map(chrono::DateTime::<chrono::Local>::from)
            })
            .unwrap_or_else(crate::app::now_local);
        let id = sooth_recordings::new_id(started);
        let mut session = Session::new(&id, "manual", started);
        if from_name.is_none() {
            session.title = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&name).to_string();
        }
        let extension = abs
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| "ogg".into());
        let file = format!("audio.{extension}");
        session.audio = vec![file.clone()];
        session.vault = Some(vault.root.to_string_lossy().to_string());
        session.duration_ms = audio_duration_ms(&abs);
        let link = session.link();
        let mut rewrites: Vec<(String, String)> = Vec::new();
        let mut transcript = None;
        let mut sources: Vec<String> = vault.backlinks_of(audio).iter().map(|b| b.source.clone()).collect();
        sources.sort();
        sources.dedup();
        for source in &sources {
            let content = self
                .tabs
                .iter()
                .find_map(|t| match &t.kind {
                    TabKind::Note(n) if &n.path == source => Some(n.text.clone()),
                    _ => None,
                })
                .or_else(|| vault.read_text(source).ok())
                .unwrap_or_default();
            let mut changed = false;
            let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
            for (index, line) in lines.iter_mut().enumerate() {
                let mut found = Vec::new();
                parse::links_in_line(line, index, &mut found);
                for link_found in found.iter().rev() {
                    if !link_found.embed || vault.resolve(&link_found.target, source).as_deref() != Some(audio) {
                        continue;
                    }
                    line.replace_range(link_found.start..link_found.end, &link);
                    changed = true;
                    if transcript.is_none() {
                        transcript = sooth_recordings::extract_transcript(&content, index);
                    }
                }
            }
            if changed {
                if session.note.is_none() {
                    session.note = Some(source.clone());
                }
                rewrites.push((source.clone(), lines.join("\n")));
            }
        }
        sooth_recordings::move_file(&abs, &session.dir().join(&file)).map_err(|e| e.to_string())?;
        if let Some(text) = &transcript {
            let _ = std::fs::write(session.dir().join(sooth_recordings::TRANSCRIPT_FILE), text);
            session.transcript = Some(sooth_recordings::TRANSCRIPT_FILE.to_string());
        }
        sooth_recordings::save(&session).map_err(|e| e.to_string())?;
        for (path, content) in rewrites {
            let mut in_tab = false;
            for tab in &mut self.tabs {
                if let TabKind::Note(note) = &mut tab.kind
                    && note.path == path
                {
                    note.text = content.clone();
                    note.edited_at = Some(Instant::now());
                    in_tab = true;
                }
            }
            if !in_tab
                && let Some(vault) = &mut self.vault
                && let Err(err) = vault.write_text(&path, &content)
            {
                self.error(err.to_string());
            }
        }
        if let Some(vault) = &mut self.vault {
            vault.forget(audio);
        }
        self.tabs.retain(|t| t.path() != Some(audio));
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        self.invalidate_sessions();
        Ok(id)
    }

    pub fn move_all_recordings_out(&mut self, audios: Vec<String>) {
        let mut moved: u64 = 0;
        let mut failed = Vec::new();
        for audio in audios {
            match self.move_recording_out(&audio) {
                Ok(_) => moved += 1,
                Err(err) => failed.push(format!("{}: {err}", sooth_vault::name_of(&audio))),
            }
        }
        if failed.is_empty() {
            self.notify(tn("recordings.moved_out", moved, &[]));
        } else {
            self.error(tf(
                "recordings.moved_out_partial",
                &[
                    ("moved", &moved),
                    ("failed", &failed.len()),
                    ("errors", &failed.join("; ")),
                ],
            ));
        }
    }
}

enum Action {
    Open(String),
    OpenNote(String),
    Transcribe(String),
    Trash(String),
    CopyTranscript(Box<Session>),
    MoveOut(String),
    MoveAllOut(Vec<String>),
    TranscribeMany(Vec<String>),
}

fn header(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        page_header(ui, t("recordings.title"), t("recordings.subtitle"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.recording.is_idle() {
                if widgets::Button::new(t("recordings.record"))
                    .icon(icons::RECORD)
                    .icon_color(palette.red)
                    .show(ui)
                    .clicked()
                {
                    app.update_destination();
                    let result = app.recording.start_manual();
                    app.recording_action(result);
                }
            } else if widgets::Button::primary(t("recordings.stop"))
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
}

fn session_row(app: &mut App, ui: &mut Ui, row: &RecordingRow, busy: bool, actions: &mut Vec<Action>) {
    let palette = Palette::of(ui.ctx());
    let session = &row.session;
    let url = &row.url;
    let local = &row.audio;
    Frame::new()
        .fill(palette.well)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (title_clicked, _) = egui::containers::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    let title = if session.title.trim().is_empty() {
                        session
                            .started()
                            .map(|d| d.format(t("recordings.datetime_format")).to_string())
                            .unwrap_or_else(|| session.id.clone())
                    } else {
                        session.title.clone()
                    };
                    ui.add(
                        egui::Label::new(RichText::new(title).font(theme::semibold(13.5)).color(palette.text))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                },
                |ui| {
                    if widgets::icon_button(ui, icons::TRASH, t("recordings.delete")).clicked() {
                        actions.push(Action::Trash(session.id.clone()));
                    }
                    if widgets::icon_button(ui, icons::ARROW_SQUARE_OUT, t("recordings.open")).clicked() {
                        actions.push(Action::Open(session.id.clone()));
                    }
                    if session.transcript.is_some()
                        && widgets::icon_button(ui, icons::COPY, t("recordings.copy_transcript")).clicked()
                    {
                        actions.push(Action::CopyTranscript(Box::new(session.clone())));
                    }
                    if busy {
                        ui.add(egui::Spinner::new().size(14.0));
                    } else if local.is_some()
                        && widgets::Button::new(if session.transcript.is_some() {
                            t("recordings.transcribe_again")
                        } else {
                            t("recordings.transcribe")
                        })
                        .icon(icons::TEXT_ALIGN_LEFT)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Transcribe(url.clone()));
                    }
                    if session.transcript.is_some() {
                        widgets::chip(
                            ui,
                            t("recordings.transcribed"),
                            palette.green,
                            palette.soft(palette.green),
                        );
                    }
                    if session.origin == "auto" {
                        widgets::chip(
                            ui,
                            t("recordings.meeting"),
                            palette.accent,
                            palette.soft(palette.accent),
                        );
                    }
                    if !session.frames.is_empty() {
                        ui.label(
                            RichText::new(format!("{} {}", icons::MONITOR, session.frames.len()))
                                .font(theme::mono(11.5))
                                .color(palette.text_tertiary),
                        );
                    }
                    if row.audio_bytes + row.frame_bytes > 0 {
                        ui.label(
                            RichText::new(size_label(row.audio_bytes + row.frame_bytes))
                                .font(theme::mono(11.5))
                                .color(palette.text_tertiary),
                        )
                        .on_hover_text(sizes_tooltip(row.audio_bytes, row.frame_bytes));
                    }
                    ui.label(
                        RichText::new(duration_label(session.duration_ms))
                            .font(theme::mono(11.5))
                            .color(palette.text_tertiary),
                    );
                },
            );
            if title_clicked {
                actions.push(Action::Open(session.id.clone()));
            }
            ui.add_space(4.0);
            match local {
                Some(audio) => {
                    let width = ui.available_width();
                    app.media
                        .audio_widget_labeled(ui, url, audio, width, &session.duration_text());
                }
                None => {
                    ui.label(
                        RichText::new(t("recordings.audio_elsewhere"))
                            .font(theme::regular(12.0))
                            .color(palette.text_tertiary),
                    );
                }
            }
            if let Some(note) = &session.note
                && app.vault.as_ref().is_some_and(|v| v.files.contains_key(note))
            {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(icons::LINK)
                            .font(theme::regular(12.0))
                            .color(palette.text_tertiary),
                    );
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
                        actions.push(Action::OpenNote(note.clone()));
                    }
                });
            }
        });
    ui.add_space(8.0);
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let filter_id = ui.scope_id().with("recordings-filter");
    let mut filter = ui.data(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
    header(app, ui);
    ui.add_space(10.0);
    if app.vault.is_none() {
        return;
    }
    let needle = filter.to_lowercase();
    let vault_root = app.vault.as_ref().map(|v| v.root.clone());
    app.recordings_list.poll(vault_root.as_deref(), ui.ctx());
    let rows = app.recordings_list.rows.clone();
    let shown: Vec<&RecordingRow> = rows
        .iter()
        .filter(|row| needle.is_empty() || row.search.contains(&needle))
        .collect();
    let Some(vault) = &app.vault else {
        return;
    };
    let legacy: Vec<String> = vault
        .files
        .iter()
        .filter(|(path, entry)| entry.kind == FileKind::Audio && path.to_lowercase().contains(&needle))
        .map(|(path, _)| path.clone())
        .collect();
    let pending: Vec<String> = shown
        .iter()
        .filter(|row| row.session.transcript.is_none() && row.audio.is_some())
        .map(|row| row.url.clone())
        .collect();
    let total_bytes = app.recordings_list.bytes;
    let mut actions = Vec::new();
    ui.horizontal(|ui| {
        widgets::search_field(ui, "recordings-search", &mut filter, t("recordings.filter"), 260.0);
        ui.label(
            RichText::new(tn(
                "recordings.summary",
                shown.len() as u64,
                &[("pending", &pending.len()), ("size", &size_label(total_bytes))],
            ))
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, icons::FOLDER_OPEN, t("recordings.open_folder")).clicked() {
                let _ = std::fs::create_dir_all(sooth_recordings::root());
                crate::media::open_external(&sooth_recordings::root());
            }
            if !pending.is_empty()
                && widgets::Button::new(t("recordings.transcribe_pending"))
                    .icon(icons::TEXT_ALIGN_LEFT)
                    .small()
                    .show(ui)
                    .clicked()
            {
                actions.push(Action::TranscribeMany(pending.clone()));
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(filter_id, filter));
    ui.add_space(8.0);
    let status = app.transcription.status();
    ScrollArea::vertical()
        .id_salt("recordings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !legacy.is_empty()
                && let Some(vault) = &app.vault
            {
                Frame::new()
                    .fill(palette.soft(palette.orange))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::containers::Sides::new().shrink_left().wrap().show(
                            ui,
                            |ui| {
                                ui.label(
                                    RichText::new(tn(
                                        "recordings.legacy_inside_vault",
                                        legacy.len() as u64,
                                        &[("icon", &icons::WARNING)],
                                    ))
                                    .font(theme::semibold(13.0))
                                    .color(palette.text),
                                );
                            },
                            |ui| {
                                if widgets::Button::primary(t("recordings.move_all_out"))
                                    .small()
                                    .show(ui)
                                    .clicked()
                                {
                                    actions.push(Action::MoveAllOut(legacy.clone()));
                                }
                            },
                        );
                        ui.label(
                            RichText::new(t("recordings.move_out_explanation"))
                                .font(theme::regular(12.0))
                                .color(palette.text_secondary),
                        );
                        ui.add_space(4.0);
                        for audio in &legacy {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(sooth_vault::name_of(audio))
                                        .font(theme::regular(12.5))
                                        .color(palette.text),
                                );
                                if legacy_transcribed(vault, audio) {
                                    widgets::chip(
                                        ui,
                                        t("recordings.transcribed"),
                                        palette.green,
                                        palette.soft(palette.green),
                                    );
                                }
                                if ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(t("recordings.move"))
                                                .font(theme::regular(12.0))
                                                .color(palette.accent),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(Action::MoveOut(audio.clone()));
                                }
                            });
                        }
                    });
                ui.add_space(10.0);
            }
            if !app.recordings_list.loaded() {
                ui.add(egui::Spinner::new().size(18.0));
            } else if shown.is_empty() {
                widgets::empty_state(
                    ui,
                    icons::WAVEFORM,
                    t("recordings.empty_title"),
                    t("recordings.empty_hint"),
                );
            }
            let width = ui.available_width();
            let mut last_day = "";
            for row in &shown {
                let first_of_day = row.day != last_day;
                last_day = &row.day;
                let key = format!("{}:{}", row.session.id, u8::from(first_of_day));
                let height = app
                    .recordings_list
                    .heights
                    .get(&key)
                    .copied()
                    .unwrap_or(if first_of_day {
                        ESTIMATED_ROW + 28.0
                    } else {
                        ESTIMATED_ROW
                    });
                let rect = Rect::from_min_size(ui.cursor().min, vec2(width, height));
                if !ui.is_rect_visible(rect) {
                    ui.allocate_space(vec2(width, height));
                    continue;
                }
                let busy = status.current.as_deref() == Some(row.url.as_str()) || status.pending.contains(&row.url);
                let block = ui.scope(|ui| {
                    if first_of_day {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(&row.day)
                                .font(theme::semibold(12.0))
                                .color(palette.text_secondary),
                        );
                        ui.add_space(4.0);
                    }
                    session_row(app, ui, row, busy, &mut actions);
                });
                app.recordings_list.heights.insert(key, block.response.rect.height());
            }
        });
    for action in actions {
        match action {
            Action::Open(id) => app.open_recording(&id),
            Action::OpenNote(path) => app.open_path(&path, false),
            Action::Transcribe(url) => app.transcribe(&url),
            Action::TranscribeMany(urls) => {
                for url in urls {
                    app.transcribe(&url);
                }
            }
            Action::Trash(id) => app.dialog = Some(Dialog::ConfirmDeleteRecording(id)),
            Action::CopyTranscript(session) => copy_transcript(app, ui.ctx(), &session),
            Action::MoveOut(audio) => match app.move_recording_out(&audio) {
                Ok(_) => app.notify(tf(
                    "recordings.moved_out_one",
                    &[("name", &sooth_vault::name_of(&audio))],
                )),
                Err(err) => app.error(err),
            },
            Action::MoveAllOut(audios) => app.move_all_recordings_out(audios),
        }
    }
}
