use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::Local;
use sooth_api::egui::{self, Align, Frame, Id, Layout, Margin, RichText, ScrollArea, Sense, Stroke};
use sooth_api::theme::{self, Palette};
use sooth_api::{Host, icons, widgets};
use sooth_recordings::Session;
use sooth_time::{Active, Period};

use crate::i18n::{t, tn};

const REFRESH: Duration = Duration::from_secs(5);

pub struct TimeState {
    root: PathBuf,
    board: String,
    loaded: Option<Instant>,
    pub periods: Vec<Period>,
    pub totals: HashMap<String, i64>,
    pub today: i64,
    pub active: Option<Active>,
    sessions: Option<(Instant, Vec<Session>)>,
}

pub fn board_key(path: &Path, root: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

pub fn format_clock(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!("{}:{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
}

impl TimeState {
    pub fn new(path: &Path, host: &dyn Host) -> Self {
        let root = host.vault_root();
        Self {
            board: board_key(path, &root),
            root,
            loaded: None,
            periods: Vec::new(),
            totals: HashMap::new(),
            today: 0,
            active: None,
            sessions: None,
        }
    }

    pub fn set_path(&mut self, path: &Path) {
        self.board = board_key(path, &self.root);
        self.loaded = None;
    }

    pub fn board(&self) -> &str {
        &self.board
    }

    pub fn refresh(&mut self, force: bool) {
        if !force && self.loaded.is_some_and(|t| t.elapsed() < REFRESH) {
            return;
        }
        self.loaded = Some(Instant::now());
        self.periods = sooth_time::read_all(&self.root)
            .into_iter()
            .filter(|p| p.board == self.board)
            .collect();
        self.totals.clear();
        for period in &self.periods {
            *self.totals.entry(period.card.clone()).or_default() += period.duration().num_seconds();
        }
        let today = Local::now().date_naive();
        self.today = self.periods.iter().map(|p| p.within(today, today).num_seconds()).sum();
        self.active = sooth_time::active(&self.root);
        if let Some(active) = &self.active
            && active.board == self.board
        {
            self.today += active
                .elapsed()
                .num_seconds()
                .min((Local::now() - sooth_time::day_bounds(today).0).num_seconds());
        }
    }

    pub fn active_card(&self) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|a| a.board == self.board)
            .map(|a| a.card.as_str())
    }

    pub fn active_elsewhere(&self) -> Option<&Active> {
        self.active.as_ref().filter(|a| a.board != self.board)
    }

    pub fn total(&self, card: &str) -> i64 {
        let stored = self.totals.get(card).copied().unwrap_or(0);
        let running = match &self.active {
            Some(a) if a.board == self.board && a.card == card => a.elapsed().num_seconds(),
            _ => 0,
        };
        stored + running
    }

    pub fn start(&mut self, card: &str, title: &str, project: Option<String>) -> Result<(), String> {
        sooth_time::start(&self.root, &self.board, card, title, project).map_err(|e| e.to_string())?;
        self.refresh(true);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        sooth_time::stop(&self.root).map_err(|e| e.to_string())?;
        self.refresh(true);
        Ok(())
    }

    fn sessions(&mut self) -> &[Session] {
        let stale = self.sessions.as_ref().is_none_or(|(t, _)| t.elapsed() > REFRESH);
        if stale {
            let list = sooth_recordings::list_for(&self.root);
            self.sessions = Some((Instant::now(), list));
        }
        self.sessions.as_ref().map(|(_, s)| s.as_slice()).unwrap_or(&[])
    }

    pub fn recordings_for(&mut self, card: &str, title: &str) -> Vec<Session> {
        let board = self.board.clone();
        self.sessions()
            .iter()
            .filter(|s| {
                let by_id = s.card_id.as_deref() == Some(card) && s.board.as_deref().is_none_or(|b| b == board);
                let by_import = card.strip_prefix("kb").is_some() && s.card.as_deref() == Some(title);
                by_id || by_import
            })
            .cloned()
            .collect()
    }
}

pub enum DetailAction {
    Close,
    Start,
    Stop,
    OpenRecording(String),
}

pub fn detail_sheet(
    ctx: &egui::Context,
    time: &mut TimeState,
    card: &str,
    title: &str,
    tags: &[String],
    lane: &str,
    host: &mut dyn Host,
) -> Option<DetailAction> {
    let palette = Palette::of(ctx);
    let mut action = None;
    let periods: Vec<Period> = time.periods.iter().filter(|p| p.card == card).cloned().collect();
    let total = time.total(card);
    let active = time.active_card() == Some(card);
    let recordings = time.recordings_for(card, title);
    let modal = egui::Modal::new(Id::unique(("kanban-card-detail", card)))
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
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).font(theme::bold(18.0)).color(palette.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, t("kanban.time.close")).clicked() {
                                action = Some(DetailAction::Close);
                            }
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        widgets::chip(ui, lane, palette.text_secondary, palette.fill);
                        for tag in tags {
                            widgets::chip(ui, &format!("#{tag}"), palette.accent, palette.soft(palette.accent));
                        }
                    });
                    ui.add_space(12.0);
                    Frame::new()
                        .fill(palette.well)
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    let headline = if active {
                                        format_clock(total)
                                    } else {
                                        sooth_time::format_minutes((total + 30) / 60)
                                    };
                                    ui.label(RichText::new(headline).font(theme::bold(20.0)).color(palette.text));
                                    ui.label(
                                        RichText::new(tn("kanban.time.periods", periods.len() as u64, &[]))
                                            .font(theme::regular(11.5))
                                            .color(palette.text_secondary),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if active {
                                        if widgets::Button::primary(t("kanban.time.stop"))
                                            .icon(icons::STOP)
                                            .tint(palette.red)
                                            .show(ui)
                                            .clicked()
                                        {
                                            action = Some(DetailAction::Stop);
                                        }
                                    } else if widgets::Button::primary(t("kanban.time.start"))
                                        .icon(icons::PLAY)
                                        .show(ui)
                                        .clicked()
                                    {
                                        action = Some(DetailAction::Start);
                                    }
                                });
                            });
                        });
                    ui.add_space(12.0);
                    if !recordings.is_empty() {
                        widgets::section_title(ui, t("kanban.time.recordings"));
                        for session in &recordings {
                            let response = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(format!("{} {}", icons::MICROPHONE, session.label()))
                                            .font(theme::regular(13.0))
                                            .color(palette.accent),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if response.clicked() {
                                action = Some(DetailAction::OpenRecording(session.id.clone()));
                            }
                        }
                        ui.add_space(10.0);
                    }
                    widgets::section_title(ui, t("kanban.time.time"));
                    if periods.is_empty() {
                        ui.label(RichText::new(t("kanban.time.no_periods")).color(palette.text_tertiary));
                    }
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for period in periods.iter().rev() {
                            let (Some(start), Some(end)) = (period.start(), period.end()) else {
                                continue;
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(start.format(t("kanban.time.date_format")).to_string())
                                        .font(theme::mono(12.0))
                                        .color(palette.text_secondary),
                                );
                                ui.label(
                                    RichText::new(format!("{} - {}", start.format("%H:%M"), end.format("%H:%M")))
                                        .font(theme::mono(12.0))
                                        .color(palette.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let seconds = period.duration().num_seconds();
                                    let spent = if seconds < 60 {
                                        "< 1 min".to_string()
                                    } else {
                                        sooth_time::format_minutes((seconds + 30) / 60)
                                    };
                                    ui.label(
                                        RichText::new(spent)
                                            .font(theme::mono(12.0))
                                            .color(palette.text_secondary),
                                    );
                                });
                            });
                        }
                    });
                });
        });
    if modal.should_close() && action.is_none() {
        action = Some(DetailAction::Close);
    }
    if let Some(DetailAction::OpenRecording(id)) = &action {
        host.open_url(&format!("{}{id}", sooth_recordings::LINK_PREFIX));
    }
    action
}
