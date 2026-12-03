use chrono::{DateTime, Datelike, Local, Weekday};
use egui::{Align, Color32, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_recordings::Session;

use crate::app::App;
use crate::i18n::{t, tf, tn};
use crate::views::dialogs::Dialog;
use crate::views::recordings::{duration_label, size_label, url_of};

pub struct RecordingTab {
    pub id: String,
    pub session: Session,
    title: String,
    transcript: Option<String>,
    sizes: (u64, u64),
    loaded_at: std::time::Instant,
}

pub fn day_label(date: DateTime<Local>) -> String {
    let weekday = match date.weekday() {
        Weekday::Mon => t("recording.weekday.monday"),
        Weekday::Tue => t("recording.weekday.tuesday"),
        Weekday::Wed => t("recording.weekday.wednesday"),
        Weekday::Thu => t("recording.weekday.thursday"),
        Weekday::Fri => t("recording.weekday.friday"),
        Weekday::Sat => t("recording.weekday.saturday"),
        Weekday::Sun => t("recording.weekday.sunday"),
    };
    tf(
        "recording.day_label",
        &[
            ("weekday", &weekday),
            ("date", &date.format(t("recording.date_format"))),
        ],
    )
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

pub fn frame_at(session: &Session, at_ms: u64, screen: Option<u32>) -> Option<usize> {
    session
        .frames
        .iter()
        .enumerate()
        .filter(|(_, f)| screen.is_none_or(|s| f.screen == s) && f.at_ms <= at_ms)
        .max_by_key(|(_, f)| f.at_ms)
        .map(|(index, _)| index)
        .or_else(|| session.frames.iter().position(|f| screen.is_none_or(|s| f.screen == s)))
}

impl RecordingTab {
    pub fn new(session: Session) -> Self {
        Self {
            id: session.id.clone(),
            title: session.title.clone(),
            transcript: session.transcript_text(),
            sizes: session.media_sizes(),
            session,
            loaded_at: std::time::Instant::now(),
        }
    }

    pub fn label(&self) -> String {
        if !self.session.title.trim().is_empty() {
            return self.session.title.clone();
        }
        self.session
            .started()
            .map(|d| {
                tf(
                    "recording.untitled_at",
                    &[("when", &d.format(t("recording.short_datetime_format")))],
                )
            })
            .unwrap_or_else(|| t("recording.untitled").into())
    }

    fn reload(&mut self) {
        if let Some(session) = sooth_recordings::load(&self.id) {
            self.transcript = session.transcript_text();
            self.sizes = session.media_sizes();
            self.session = session;
        }
        self.loaded_at = std::time::Instant::now();
    }
}

enum Action {
    Seek(f64),
    Transcribe,
    OpenNote(String),
    Folder,
    Trash,
    CopyTranscript(String),
    Rename(String),
}

pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let palette = Palette::of(ui.ctx());
    let Some(crate::workspace::TabKind::Recording(tab)) = app.tabs.get_mut(index).map(|t| &mut t.kind) else {
        return;
    };
    if tab.loaded_at.elapsed() > std::time::Duration::from_secs(4) {
        tab.reload();
    }
    let session = tab.session.clone();
    let url = url_of(&session.id);
    let audio = session.main_audio();
    let mut actions = Vec::new();
    let position_ms = (app.media.position_of(&url).unwrap_or(0.0) * 1000.0) as u64;
    let status = app.transcription.status();
    let busy = status.current.as_deref() == Some(url.as_str()) || status.pending.contains(&url);
    ScrollArea::vertical()
        .id_salt(("recording", &session.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(28, 20)).show(ui, |ui| {
                ui.set_max_width(980.0);
                let Some(crate::workspace::TabKind::Recording(tab)) = app.tabs.get_mut(index).map(|t| &mut t.kind)
                else {
                    return;
                };
                let hint = tab.label();
                let response = ui.add(
                    egui::TextEdit::singleline(&mut tab.title)
                        .font(theme::display(24.0))
                        .hint_text(
                            RichText::new(hint)
                                .font(theme::display(24.0))
                                .color(palette.text_tertiary),
                        )
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
                if response.lost_focus() && tab.title != session.title {
                    actions.push(Action::Rename(tab.title.clone()));
                }
                let transcript = tab.transcript.clone();
                let (audio_bytes, frame_bytes) = tab.sizes;
                ui.horizontal_wrapped(|ui| {
                    let mut meta = Vec::new();
                    if let Some(started) = session.started() {
                        meta.push(tf(
                            "recording.day_time",
                            &[
                                ("day", &day_label(started)),
                                ("time", &started.format(t("recording.time_format"))),
                            ],
                        ));
                    }
                    meta.push(duration_label(session.duration_ms));
                    meta.push(if session.origin == "auto" {
                        t("recording.origin_meeting").into()
                    } else {
                        t("recording.origin_manual").into()
                    });
                    if !session.frames.is_empty() {
                        meta.push(tn("recording.screens", session.frames.len() as u64, &[]));
                    }
                    meta.push(size_label(audio_bytes + frame_bytes));
                    ui.label(
                        RichText::new(meta.join("  ·  "))
                            .font(theme::regular(12.5))
                            .color(palette.text_secondary),
                    )
                    .on_hover_text(crate::views::recordings::sizes_tooltip(audio_bytes, frame_bytes));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::TRASH, t("recording.delete")).clicked() {
                            actions.push(Action::Trash);
                        }
                        if widgets::icon_button(ui, icons::FOLDER_OPEN, t("recording.open_folder")).clicked() {
                            actions.push(Action::Folder);
                        }
                        if let Some(note) = &session.note
                            && widgets::Button::new(sooth_vault::stem_of(note))
                                .icon(icons::FILE_TEXT)
                                .small()
                                .show(ui)
                                .clicked()
                        {
                            actions.push(Action::OpenNote(note.clone()));
                        }
                        if let Some(text) = transcript.as_ref().filter(|t| !t.trim().is_empty())
                            && widgets::Button::new(t("recording.copy_transcript"))
                                .icon(icons::COPY)
                                .small()
                                .show(ui)
                                .clicked()
                        {
                            actions.push(Action::CopyTranscript(text.clone()));
                        }
                        if busy {
                            ui.add(egui::Spinner::new().size(14.0));
                        } else if audio.is_some()
                            && widgets::Button::new(if transcript.is_some() {
                                t("recording.transcribe_again")
                            } else {
                                t("recording.transcribe")
                            })
                            .icon(icons::TEXT_ALIGN_LEFT)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            actions.push(Action::Transcribe);
                        }
                    });
                });
                ui.add_space(12.0);
                match &audio {
                    Some(path) => {
                        let width = ui.available_width();
                        app.media
                            .audio_widget_labeled(ui, &url, path, width, &session.duration_text());
                    }
                    None => {
                        ui.label(RichText::new(t("recording.audio_elsewhere")).color(palette.text_tertiary));
                    }
                }
                if !session.frames.is_empty() {
                    ui.add_space(14.0);
                    frames(app, ui, &session, position_ms, &mut actions);
                }
                if !session.markers.is_empty() {
                    ui.add_space(14.0);
                    widgets::section_title(ui, t("recording.markers"));
                    for marker in &session.markers {
                        ui.horizontal(|ui| {
                            let stamp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(clock(marker.at_ms))
                                            .font(theme::mono(12.5))
                                            .color(palette.accent),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if stamp.clicked() {
                                actions.push(Action::Seek(marker.at_ms as f64 / 1000.0));
                            }
                            ui.label(RichText::new(&marker.label).color(palette.text));
                        });
                    }
                }
                ui.add_space(14.0);
                widgets::section_title(ui, t("recording.transcript"));
                match &transcript {
                    Some(text) => transcript_view(ui, text, position_ms, &mut actions),
                    None => {
                        ui.label(
                            RichText::new(if busy {
                                t("recording.transcribing")
                            } else {
                                t("recording.not_transcribed")
                            })
                            .color(palette.text_tertiary),
                        );
                    }
                }
            });
        });
    for action in actions {
        match action {
            Action::Seek(seconds) => {
                if let Some(path) = &audio {
                    app.media.seek_seconds(&url, path, seconds);
                }
            }
            Action::Transcribe => app.transcribe(&url),
            Action::OpenNote(note) => app.open_path(&note, true),
            Action::Folder => crate::media::open_external(&session.dir()),
            Action::Trash => app.dialog = Some(Dialog::ConfirmDeleteRecording(session.id.clone())),
            Action::CopyTranscript(text) => {
                ui.ctx().copy_text(text);
                app.notify(t("recording.transcript_copied"));
            }
            Action::Rename(title) => {
                if let Some(mut stored) = sooth_recordings::load(&session.id) {
                    stored.title = title.trim().to_string();
                    match sooth_recordings::save(&stored) {
                        Ok(()) => {
                            if let Some(crate::workspace::TabKind::Recording(tab)) =
                                app.tabs.get_mut(index).map(|t| &mut t.kind)
                            {
                                tab.session = stored;
                            }
                            app.invalidate_sessions();
                        }
                        Err(err) => app.error(err.to_string()),
                    }
                }
            }
        }
    }
}

fn parse_stamp(line: &str) -> Option<(u64, &str)> {
    let rest = line.strip_prefix('[')?;
    let (stamp, text) = rest.split_once(']')?;
    let parts: Vec<u64> = stamp.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    Some((seconds * 1000, text.trim_start()))
}

fn transcript_view(ui: &mut Ui, text: &str, position_ms: u64, actions: &mut Vec<Action>) {
    let palette = Palette::of(ui.ctx());
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let current = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| parse_stamp(l).map(|(at, _)| (i, at)))
        .filter(|(_, at)| *at <= position_ms && position_ms > 0)
        .map(|(i, _)| i)
        .next_back();
    for (index, line) in lines.iter().enumerate() {
        let active = current == Some(index);
        Frame::new()
            .fill(if active {
                palette.soft(palette.accent)
            } else {
                Color32::TRANSPARENT
            })
            .corner_radius(6)
            .inner_margin(Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| match parse_stamp(line) {
                    Some((at, rest)) => {
                        let stamp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(clock(at)).font(theme::mono(12.0)).color(palette.accent),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if stamp.clicked() {
                            actions.push(Action::Seek(at as f64 / 1000.0));
                        }
                        ui.label(RichText::new(rest).font(theme::regular(13.5)).color(palette.text));
                    }
                    None => {
                        ui.label(RichText::new(*line).font(theme::regular(13.5)).color(palette.text));
                    }
                });
            });
    }
}

fn frames(app: &mut App, ui: &mut Ui, session: &Session, position_ms: u64, actions: &mut Vec<Action>) {
    let palette = Palette::of(ui.ctx());
    let mut screens: Vec<u32> = session.frames.iter().map(|f| f.screen).collect();
    screens.sort();
    screens.dedup();
    let screen_id = ui.make_persistent_id(("recording-screen", &session.id));
    let mut screen = ui.data(|d| d.get_temp::<u32>(screen_id)).unwrap_or(screens[0]);
    if !screens.contains(&screen) {
        screen = screens[0];
    }
    if screens.len() > 1 {
        ui.horizontal(|ui| {
            for candidate in &screens {
                if widgets::chip(
                    ui,
                    &tf("recording.screen", &[("number", &(candidate + 1))]),
                    if *candidate == screen {
                        palette.accent
                    } else {
                        palette.text_secondary
                    },
                    if *candidate == screen {
                        palette.soft(palette.accent)
                    } else {
                        palette.fill
                    },
                )
                .interact(Sense::click())
                .clicked()
                {
                    screen = *candidate;
                }
            }
        });
        ui.add_space(6.0);
    }
    ui.data_mut(|d| d.insert_temp(screen_id, screen));
    let Some(current) = frame_at(session, position_ms, Some(screen)) else {
        return;
    };
    let frame = &session.frames[current];
    let path = session.frame_path(frame);
    let key = format!("{}#{}", url_of(&session.id), frame.file);
    let max_height = (ui.ctx().content_rect().height() * 0.55).max(240.0);
    let aspect = if frame.width > 0 {
        frame.height as f32 / frame.width as f32
    } else {
        0.6
    };
    let width = ui.available_width().min(max_height / aspect.max(0.1));
    if path.exists() {
        let response = app.media.image_widget(ui, &key, &path, Some(width), None);
        if response.double_clicked() {
            crate::media::open_external(&path);
        }
    } else {
        ui.label(RichText::new(t("recording.screen_unavailable")).color(palette.text_tertiary));
    }
    ui.add_space(6.0);
    let thumbs: Vec<(usize, &sooth_recordings::Frame)> = session
        .frames
        .iter()
        .enumerate()
        .filter(|(_, f)| f.screen == screen)
        .collect();
    ScrollArea::horizontal()
        .id_salt(("recording-thumbs", &session.id))
        .max_height(112.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for (index, thumb) in thumbs {
                    let path = session.frame_path(thumb);
                    let key = format!("{}#{}", url_of(&session.id), thumb.file);
                    ui.vertical(|ui| {
                        let response = app.media.image_widget(ui, &key, &path, None, Some(64.0));
                        if index == current {
                            ui.painter().rect_stroke(
                                response.rect.expand(2.0),
                                4.0,
                                Stroke::new(2.0, palette.accent),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if response.interact(Sense::click()).clicked() {
                            actions.push(Action::Seek(thumb.at_ms as f64 / 1000.0));
                        }
                        ui.label(
                            RichText::new(clock(thumb.at_ms))
                                .font(theme::mono(10.5))
                                .color(palette.text_tertiary),
                        );
                    });
                    ui.add_space(4.0);
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_transcript_stamps() {
        assert_eq!(parse_stamp("[01:05] oi"), Some((65_000, "oi")));
        assert_eq!(parse_stamp("[1:00:02] fim"), Some((3_602_000, "fim")));
        assert_eq!(parse_stamp("sem tempo"), None);
    }

    #[test]
    fn picks_frame_for_position() {
        let mut session = Session::default();
        for (at, screen) in [(0, 0), (5_000, 0), (5_000, 1), (12_000, 0)] {
            session.frames.push(sooth_recordings::Frame {
                at_ms: at,
                screen,
                ..Default::default()
            });
        }
        assert_eq!(frame_at(&session, 6_000, Some(0)), Some(1));
        assert_eq!(frame_at(&session, 60_000, Some(0)), Some(3));
        assert_eq!(frame_at(&session, 6_000, Some(1)), Some(2));
        assert_eq!(frame_at(&session, 1_000, Some(1)), Some(2));
    }
}
