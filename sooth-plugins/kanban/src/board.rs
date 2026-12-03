use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sooth_api::egui::{
    self, Align, Align2, Color32, CursorIcon, Frame, Id, Key, Layout, Margin, Modifiers, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{FileView, Host, glass, icons, widgets};

use crate::i18n::{t, tf, tn};
use crate::model::{Board, Card};
use crate::time::{DetailAction, TimeState, format_clock};

pub const LANE_WIDTH: f32 = 272.0;
const SAVE_DELAY: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Card(usize, usize),
    Lane(usize),
}

enum Action {
    Toggle(usize, usize),
    Archive(usize, usize),
    Delete(usize, usize),
    Duplicate(usize, usize),
    StartEdit(usize, usize),
    CommitEdit,
    CancelEdit,
    StartAdd(usize),
    CommitAdd,
    CancelAdd,
    StartRename(usize),
    CommitRename,
    CancelRename,
    ToggleComplete(usize),
    ToggleCollapse(usize),
    ArchiveDone(usize),
    AskDeleteLane(usize),
    DeleteLane(usize),
    CancelDeleteLane,
    StartNewLane,
    CommitNewLane,
    CancelNewLane,
    Restore(usize),
    DeleteArchived(usize),
    StartTimer(usize, usize),
    StopTimer,
    ShowDetail(usize, usize),
}

pub struct BoardView {
    path: PathBuf,
    board: Board,
    saved_text: String,
    dirty: bool,
    changed_at: Option<Instant>,
    filter: String,
    adding: Option<(usize, String, bool)>,
    editing: Option<(usize, usize, String, bool)>,
    renaming: Option<(usize, String, bool)>,
    confirm_delete: Option<usize>,
    new_lane: Option<(String, bool)>,
    show_archive: bool,
    time: TimeState,
    detail: Option<String>,
    timer: Option<Timer>,
}

enum Timer {
    Start(usize, usize),
    Stop,
}

fn card_project(text: &str) -> Option<String> {
    sooth_time::card_tags(text).into_iter().next()
}

pub fn decorate(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('@') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let (icon, body) = if let Some(body) = after.strip_prefix("@@{") {
            (icons::CLOCK, body)
        } else if let Some(body) = after.strip_prefix("@{") {
            (icons::CALENDAR_BLANK, body)
        } else {
            out.push('@');
            rest = &after[1..];
            continue;
        };
        match body.find('}') {
            Some(end) => {
                out.push_str(&format!("`{icon} {}`", &body[..end]));
                rest = &body[end + 1..];
            }
            None => {
                out.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn checkbox(ui: &mut Ui, done: bool, palette: &Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::click());
    let boxed = Rect::from_center_size(rect.center(), vec2(15.0, 15.0));
    if done {
        ui.painter().rect_filled(boxed, 4, palette.accent);
        ui.painter().text(
            boxed.center(),
            Align2::CENTER_CENTER,
            icons::CHECK,
            theme::regular(11.0),
            Color32::WHITE,
        );
    } else {
        let color = if response.hovered() {
            palette.accent
        } else {
            palette.text_tertiary
        };
        ui.painter()
            .rect_stroke(boxed, 4, Stroke::new(1.5, color), StrokeKind::Inside);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn ghost(ctx: &egui::Context, pointer: Pos2, text: &str, palette: &Palette) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::unique("kanban-drag-ghost"),
    ));
    let line: String = text.lines().next().unwrap_or("").chars().take(42).collect();
    let galley = painter.layout_no_wrap(line, theme::medium(13.0), palette.text);
    let rect = Rect::from_min_size(pointer + vec2(10.0, 6.0), galley.size() + vec2(20.0, 14.0));
    painter.add(palette.lift_shadow().as_shape(rect, 10));
    painter.rect_filled(rect, 10, palette.surface);
    painter.rect_stroke(rect, 10, Stroke::new(1.0, palette.accent), StrokeKind::Inside);
    painter.galley(rect.min + vec2(10.0, 7.0), galley, palette.text);
}

impl BoardView {
    pub fn open(path: &Path, host: &mut dyn Host) -> Result<Self, String> {
        let text = host.read_string(path).map_err(|e| e.to_string())?;
        Ok(Self {
            path: path.to_path_buf(),
            board: Board::parse(&text),
            saved_text: text,
            dirty: false,
            changed_at: None,
            filter: String::new(),
            adding: None,
            editing: None,
            renaming: None,
            confirm_delete: None,
            new_lane: None,
            show_archive: false,
            time: TimeState::new(path, host),
            detail: None,
            timer: None,
        })
    }

    fn find_card(&self, id: &str) -> Option<(usize, usize)> {
        self.board.lanes.iter().enumerate().find_map(|(lane, l)| {
            l.cards
                .iter()
                .position(|c| sooth_time::card_id(&c.text) == Some(id))
                .map(|index| (lane, index))
        })
    }

    fn ensure_card_id(&mut self, lane: usize, index: usize) -> Option<String> {
        let card = self.board.lanes.get_mut(lane)?.cards.get_mut(index)?;
        if let Some(id) = sooth_time::card_id(&card.text) {
            return Some(id.to_string());
        }
        let id = sooth_time::new_card_id();
        card.text = sooth_time::with_card_id(&card.text, &id);
        self.touch();
        Some(id)
    }

    fn run_timer(&mut self, host: &mut dyn Host) {
        let Some(timer) = self.timer.take() else {
            return;
        };
        let result = match timer {
            Timer::Stop => self.time.stop(),
            Timer::Start(lane, index) => {
                let Some(id) = self.ensure_card_id(lane, index) else {
                    return;
                };
                if self.dirty
                    && let Err(err) = self.write(host)
                {
                    host.error(&tf("kanban.board.save_failed", &[("error", &err)]));
                    return;
                }
                let text = self.board.lanes[lane].cards[index].text.clone();
                self.time
                    .start(&id, &sooth_time::card_title(&text), card_project(&text))
            }
        };
        if let Err(err) = result {
            host.error(&tf("kanban.board.time_failed", &[("error", &err)]));
        }
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.changed_at = Some(Instant::now());
    }

    fn write(&mut self, host: &mut dyn Host) -> Result<(), String> {
        let text = self.board.serialize();
        if text == self.saved_text {
            self.dirty = false;
            return Ok(());
        }
        host.write(&self.path, text.as_bytes()).map_err(|e| e.to_string())?;
        self.saved_text = text;
        self.dirty = false;
        self.changed_at = None;
        Ok(())
    }

    fn autosave(&mut self, ctx: &egui::Context, host: &mut dyn Host) {
        if !self.dirty {
            return;
        }
        let due = self.changed_at.is_none_or(|t| t.elapsed() >= SAVE_DELAY);
        let busy = self.editing.is_some() || self.adding.as_ref().is_some_and(|a| !a.1.is_empty());
        if due && !busy {
            if let Err(err) = self.write(host) {
                host.error(&tf("kanban.board.save_failed", &[("error", &err)]));
                self.changed_at = Some(Instant::now());
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn matches(&self, card: &Card) -> bool {
        let filter = self.filter.trim().to_lowercase();
        filter.is_empty() || card.text.to_lowercase().contains(&filter)
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::StartTimer(lane, card) => self.timer = Some(Timer::Start(lane, card)),
            Action::StopTimer => self.timer = Some(Timer::Stop),
            Action::ShowDetail(lane, card) => {
                self.detail = self.ensure_card_id(lane, card);
            }
            Action::Toggle(lane, card) => {
                if let Some(card) = self.board.lanes.get_mut(lane).and_then(|l| l.cards.get_mut(card)) {
                    let done = card.done();
                    card.set_done(!done);
                    self.touch();
                }
            }
            Action::Archive(lane, card) => {
                self.board.archive_card(lane, card);
                self.touch();
            }
            Action::Delete(lane, card) => {
                if let Some(lane) = self.board.lanes.get_mut(lane)
                    && card < lane.cards.len()
                {
                    lane.cards.remove(card);
                    self.touch();
                }
            }
            Action::Duplicate(lane, card) => {
                if let Some(lane) = self.board.lanes.get_mut(lane)
                    && let Some(copy) = lane.cards.get(card).cloned()
                {
                    lane.cards.insert(card + 1, copy);
                    self.touch();
                }
            }
            Action::StartEdit(lane, card) => {
                if let Some(text) = self
                    .board
                    .lanes
                    .get(lane)
                    .and_then(|l| l.cards.get(card))
                    .map(|c| c.text.clone())
                {
                    self.editing = Some((lane, card, text, true));
                }
            }
            Action::CommitEdit => {
                if let Some((lane, card, text, _)) = self.editing.take() {
                    let text = text.trim().to_string();
                    if let Some(lane) = self.board.lanes.get_mut(lane)
                        && let Some(existing) = lane.cards.get_mut(card)
                    {
                        if text.is_empty() {
                            lane.cards.remove(card);
                            self.touch();
                        } else if existing.text != text {
                            existing.text = text;
                            self.touch();
                        }
                    }
                }
            }
            Action::CancelEdit => self.editing = None,
            Action::StartAdd(lane) => {
                self.adding = Some((lane, String::new(), true));
            }
            Action::CommitAdd => {
                if let Some((lane, text, _)) = &mut self.adding {
                    let value = text.trim().to_string();
                    let lane_index = *lane;
                    if !value.is_empty()
                        && let Some(target) = self.board.lanes.get_mut(lane_index)
                    {
                        let mut card = Card::new(&value);
                        if target.complete {
                            card.set_done(true);
                        }
                        target.cards.push(card);
                        text.clear();
                        self.touch();
                    }
                    if let Some(adding) = &mut self.adding {
                        adding.2 = true;
                    }
                }
            }
            Action::CancelAdd => self.adding = None,
            Action::StartRename(lane) => {
                if let Some(title) = self.board.lanes.get(lane).map(|l| l.title.clone()) {
                    self.renaming = Some((lane, title, true));
                }
            }
            Action::CommitRename => {
                if let Some((lane, title, _)) = self.renaming.take() {
                    let title = title.trim().to_string();
                    if let Some(lane) = self.board.lanes.get_mut(lane)
                        && !title.is_empty()
                        && lane.title != title
                    {
                        lane.title = title;
                        self.touch();
                    }
                }
            }
            Action::CancelRename => self.renaming = None,
            Action::ToggleComplete(lane) => {
                if let Some(lane) = self.board.lanes.get_mut(lane) {
                    lane.complete = !lane.complete;
                    if lane.complete {
                        for card in &mut lane.cards {
                            card.set_done(true);
                        }
                    }
                    self.touch();
                }
            }
            Action::ToggleCollapse(lane) => {
                let count = self.board.lanes.len();
                if let Some(settings) = &mut self.board.settings {
                    let collapsed = settings.collapsed(lane);
                    settings.set_collapsed(lane, count, !collapsed);
                    self.touch();
                }
            }
            Action::ArchiveDone(lane) => {
                let done: Vec<usize> = self
                    .board
                    .lanes
                    .get(lane)
                    .map(|l| {
                        l.cards
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| c.done())
                            .map(|(i, _)| i)
                            .collect()
                    })
                    .unwrap_or_default();
                for index in done.into_iter().rev() {
                    self.board.archive_card(lane, index);
                }
                self.touch();
            }
            Action::AskDeleteLane(lane) => self.confirm_delete = Some(lane),
            Action::DeleteLane(lane) => {
                self.board.remove_lane(lane);
                self.confirm_delete = None;
                self.touch();
            }
            Action::CancelDeleteLane => self.confirm_delete = None,
            Action::StartNewLane => self.new_lane = Some((String::new(), true)),
            Action::CommitNewLane => {
                if let Some((title, _)) = self.new_lane.take() {
                    let title = title.trim();
                    if !title.is_empty() {
                        self.board.add_lane(title);
                        self.touch();
                    }
                }
            }
            Action::CancelNewLane => self.new_lane = None,
            Action::Restore(index) => {
                if let Some(archive) = &mut self.board.archive
                    && index < archive.cards.len()
                    && !self.board.lanes.is_empty()
                {
                    let mut card = archive.cards.remove(index);
                    card.set_done(self.board.lanes[0].complete);
                    self.board.lanes[0].cards.push(card);
                    self.touch();
                }
            }
            Action::DeleteArchived(index) => {
                if let Some(archive) = &mut self.board.archive
                    && index < archive.cards.len()
                {
                    archive.cards.remove(index);
                    self.touch();
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let palette = Palette::of(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::KANBAN)
                    .font(theme::icon_fill(20.0))
                    .color(palette.accent),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let title = sooth_api::display_name(&self.path);
                ui.label(RichText::new(title).font(theme::bold(20.0)).color(palette.text));
                let archived = self.board.archive.as_ref().map(|a| a.cards.len()).unwrap_or(0);
                let mut parts = vec![
                    tn("kanban.board.columns", self.board.lanes.len() as u64, &[]),
                    tn("kanban.cards", self.board.total_cards() as u64, &[]),
                ];
                if archived > 0 {
                    parts.push(tn("kanban.board.archived", archived as u64, &[]));
                }
                if self.time.today >= 60 {
                    let duration = sooth_time::format_minutes((self.time.today + 30) / 60);
                    parts.push(tf("kanban.board.today", &[("duration", &duration)]));
                }
                if self.dirty {
                    parts.push(t("kanban.board.saving").to_string());
                }
                let subtitle = parts.join(" · ");
                ui.label(
                    RichText::new(subtitle)
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.time.active_card().is_some() {
                    let elapsed = self
                        .time
                        .active
                        .as_ref()
                        .map(|a| a.elapsed().num_seconds())
                        .unwrap_or(0);
                    if widgets::Button::primary(&format_clock(elapsed))
                        .icon(icons::STOP)
                        .tint(palette.red)
                        .small()
                        .show(ui)
                        .on_hover_text(t("kanban.board.stop_timer"))
                        .clicked()
                    {
                        actions.push(Action::StopTimer);
                    }
                } else if let Some(other) = self.time.active_elsewhere() {
                    ui.label(
                        RichText::new(format!(
                            "{} {} · {}",
                            icons::TIMER,
                            other.title,
                            format_clock(other.elapsed().num_seconds())
                        ))
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                    )
                    .on_hover_text(tf("kanban.board.timer_active_in", &[("board", &other.board)]));
                }
                if widgets::Button::new(t("kanban.board.new_column"))
                    .icon(icons::PLUS)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    actions.push(Action::StartNewLane);
                }
                let archived = self.board.archive.as_ref().map(|a| a.cards.len()).unwrap_or(0);
                if archived > 0 {
                    let label = if self.show_archive {
                        t("kanban.board.hide_archive")
                    } else {
                        t("kanban.board.archive")
                    };
                    if widgets::Button::new(label)
                        .icon(icons::ARCHIVE)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        self.show_archive = !self.show_archive;
                    }
                }
                widgets::search_field(
                    ui,
                    ("kanban-filter", &self.path),
                    &mut self.filter,
                    t("kanban.board.filter_cards"),
                    220.0,
                );
            });
        });
        ui.add_space(10.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn card_ui(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn Host,
        lane: usize,
        index: usize,
        card: &Card,
        dragging: Option<Drag>,
        actions: &mut Vec<Action>,
    ) -> Rect {
        let palette = Palette::of(ui.ctx());
        let width = ui.available_width();
        if let Some((edit_lane, edit_card, text, focus)) = &mut self.editing
            && *edit_lane == lane
            && *edit_card == index
        {
            let id = Id::unique(("kanban-edit", &self.path));
            let has_focus = ui.memory(|m| m.has_focus(id));
            if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
                actions.push(Action::CommitEdit);
            }
            if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                actions.push(Action::CancelEdit);
            }
            let response = Frame::new()
                .fill(palette.surface)
                .corner_radius(10)
                .stroke(Stroke::new(1.5, palette.accent))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    let edit = ui.add(
                        TextEdit::multiline(text)
                            .id(id)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .frame(Frame::NONE)
                            .font(theme::regular(13.5)),
                    );
                    if *focus {
                        edit.request_focus();
                        *focus = false;
                    } else if edit.lost_focus() && !ui.input(|i| i.key_pressed(Key::Escape)) {
                        actions.push(Action::CommitEdit);
                    }
                    ui.label(
                        RichText::new(t("kanban.board.edit_hint"))
                            .font(theme::regular(10.5))
                            .color(palette.text_tertiary),
                    );
                })
                .response;
            ui.add_space(6.0);
            return response.rect;
        }
        let card_id = sooth_time::card_id(&card.text).map(str::to_string);
        let id = Id::unique(("kanban-card", &self.path, lane, index));
        let estimate = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(44.0);
        let top = ui.cursor().min;
        let hit = Rect::from_min_size(top, vec2(width, estimate));
        let response = ui.interact(hit, id, Sense::click_and_drag());
        response.dnd_set_drag_payload(Drag::Card(lane, index));
        let is_dragged = dragging == Some(Drag::Card(lane, index));
        let hovered = response.hovered() && dragging.is_none();
        let frame = Frame::new()
            .fill(if hovered {
                palette.surface
            } else {
                palette.glass_surface
            })
            .corner_radius(10)
            .shadow(if is_dragged {
                egui::Shadow::NONE
            } else {
                palette.card_shadow()
            })
            .stroke(Stroke::new(
                1.0,
                if hovered {
                    palette.accent.gamma_multiply(0.5)
                } else {
                    palette.separator.gamma_multiply(0.6)
                },
            ))
            .inner_margin(Margin {
                left: 8,
                right: 10,
                top: 6,
                bottom: 4,
            });
        let shown = ui.scope_builder(UiBuilder::new(), |ui| {
            if is_dragged {
                ui.set_opacity(0.35);
            }
            frame.show(ui, |ui| {
                ui.set_width(width - 18.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if card.check.is_some() && checkbox(ui, card.done(), &palette).clicked() {
                        actions.push(Action::Toggle(lane, index));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let text = decorate(&sooth_time::strip_card_id(&card.text));
                        if card.done() {
                            ui.set_opacity(0.6);
                        }
                        if text.trim().is_empty() {
                            ui.label(
                                RichText::new(t("kanban.board.empty_card"))
                                    .italics()
                                    .color(palette.text_tertiary),
                            );
                        } else {
                            host.render_markdown(ui, &text, &self.path);
                        }
                        if let Some(id) = card_id.as_deref() {
                            let total = self.time.total(id);
                            let running = self.time.active_card() == Some(id);
                            if total >= 60 || running {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let (icon, color, label) = if running {
                                        (icons::RECORD, palette.red, format_clock(self.time.total(id)))
                                    } else {
                                        (
                                            icons::TIMER,
                                            palette.text_tertiary,
                                            sooth_time::format_minutes((total + 30) / 60),
                                        )
                                    };
                                    ui.label(RichText::new(icon).font(theme::regular(11.0)).color(color));
                                    ui.label(RichText::new(label).font(theme::mono(11.0)).color(color));
                                });
                            }
                        }
                    });
                });
            })
        });
        let running = card_id.as_deref().is_some_and(|id| self.time.active_card() == Some(id));
        let pointer_inside = ui.rect_contains_pointer(shown.response.rect);
        if (pointer_inside || running) && dragging.is_none() {
            let button = Rect::from_min_size(
                pos2(shown.response.rect.max.x - 30.0, shown.response.rect.min.y + 6.0),
                vec2(22.0, 22.0),
            );
            let timer_id = id.with("timer");
            let timer = ui.interact(button, timer_id, Sense::click());
            let color = if running {
                palette.red
            } else if timer.hovered() {
                palette.accent
            } else {
                palette.text_secondary
            };
            if timer.hovered() {
                ui.painter().rect_filled(button, 6, palette.fill);
            }
            ui.painter().text(
                button.center(),
                Align2::CENTER_CENTER,
                if running { icons::STOP } else { icons::PLAY },
                theme::icon_fill(13.0),
                color,
            );
            let timer = timer
                .on_hover_text(if running {
                    t("kanban.board.stop_timer")
                } else {
                    t("kanban.board.start_timer")
                })
                .on_hover_cursor(CursorIcon::PointingHand);
            if timer.clicked() {
                actions.push(if running {
                    Action::StopTimer
                } else {
                    Action::StartTimer(lane, index)
                });
            }
        }
        let rect = shown.response.rect;
        ui.data_mut(|d| d.insert_temp(id, rect.height()));
        if (rect.height() - estimate).abs() > 0.5 {
            ui.ctx().request_repaint();
        }
        if hovered && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary)) {
            actions.push(Action::StartEdit(lane, index));
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if let Some(pointer) = ui.ctx().pointer_latest_pos() {
                ghost(ui.ctx(), pointer, &card.text, &palette);
            }
        }
        egui::Popup::context_menu(&response).show(|ui| {
            ui.set_max_width(230.0);
            if widgets::menu_item(ui, icons::INFO, t("kanban.board.details_and_time"), false) {
                actions.push(Action::ShowDetail(lane, index));
            }
            if running {
                if widgets::menu_item(ui, icons::STOP, t("kanban.board.stop_timer"), false) {
                    actions.push(Action::StopTimer);
                }
            } else if widgets::menu_item(ui, icons::PLAY, t("kanban.board.start_timer"), false) {
                actions.push(Action::StartTimer(lane, index));
            }
            ui.separator();
            if widgets::menu_item(ui, icons::PENCIL_SIMPLE, t("kanban.board.edit"), false) {
                actions.push(Action::StartEdit(lane, index));
            }
            if card.check.is_some() {
                let label = if card.done() {
                    t("kanban.board.mark_pending")
                } else {
                    t("kanban.board.mark_done")
                };
                if widgets::menu_item(ui, icons::CHECK_SQUARE, label, false) {
                    actions.push(Action::Toggle(lane, index));
                }
            }
            if widgets::menu_item(ui, icons::COPY, t("kanban.board.duplicate"), false) {
                actions.push(Action::Duplicate(lane, index));
            }
            if widgets::menu_item(ui, icons::COPY, t("kanban.board.copy_text"), false) {
                ui.ctx().copy_text(card.text.clone());
            }
            if widgets::menu_item(ui, icons::ARCHIVE, t("kanban.board.archive_card"), false) {
                actions.push(Action::Archive(lane, index));
            }
            ui.separator();
            if widgets::menu_item(ui, icons::TRASH, t("kanban.board.delete_card"), true) {
                actions.push(Action::Delete(lane, index));
            }
        });
        ui.add_space(6.0);
        rect
    }

    fn lane_header(&mut self, ui: &mut Ui, lane: usize, actions: &mut Vec<Action>) -> egui::Response {
        let palette = Palette::of(ui.ctx());
        let (title, complete, count) = {
            let l = &self.board.lanes[lane];
            (l.title.clone(), l.complete, l.cards.len())
        };
        let collapsed = self.board.settings.as_ref().is_some_and(|s| s.collapsed(lane));
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click_and_drag());
        response.dnd_set_drag_payload(Drag::Lane(lane));
        if let Some((rename_lane, text, focus)) = &mut self.renaming
            && *rename_lane == lane
        {
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(2.0, 2.0))));
            let edit = child.add(
                TextEdit::singleline(text)
                    .font(theme::semibold(13.5))
                    .desired_width(width - 8.0),
            );
            if *focus {
                edit.request_focus();
                *focus = false;
            }
            if edit.lost_focus() {
                if child.input(|i| i.key_pressed(Key::Escape)) {
                    actions.push(Action::CancelRename);
                } else {
                    actions.push(Action::CommitRename);
                }
            }
            return response;
        }
        let painter = ui.painter();
        let mut x = rect.min.x + 4.0;
        painter.text(
            pos2(x + 6.0, rect.center().y),
            Align2::CENTER_CENTER,
            icons::DOTS_THREE_VERTICAL,
            theme::regular(13.0),
            if response.hovered() {
                palette.text_secondary
            } else {
                palette.text_tertiary
            },
        );
        x += 16.0;
        if complete {
            painter.text(
                pos2(x + 6.0, rect.center().y),
                Align2::CENTER_CENTER,
                icons::CHECK_CIRCLE,
                theme::icon_fill(13.0),
                palette.green,
            );
            x += 18.0;
        }
        let galley = painter.layout_no_wrap(title, theme::semibold(13.5), palette.text);
        let max_title = (rect.max.x - x - 70.0).max(30.0);
        painter
            .with_clip_rect(Rect::from_min_max(pos2(x, rect.min.y), pos2(x + max_title, rect.max.y)))
            .galley(
                pos2(x, rect.center().y - galley.size().y / 2.0),
                galley.clone(),
                palette.text,
            );
        let chip_x = x + galley.size().x.min(max_title) + 8.0;
        let chip_text = painter.layout_no_wrap(count.to_string(), theme::mono_medium(11.0), palette.text_secondary);
        let chip = Rect::from_min_size(
            pos2(chip_x, rect.center().y - 9.0),
            vec2(chip_text.size().x + 12.0, 18.0),
        );
        painter.rect_filled(chip, 9, palette.fill_strong);
        painter.galley(
            chip.min + vec2(6.0, 9.0 - chip_text.size().y / 2.0),
            chip_text,
            palette.text_secondary,
        );
        let menu_rect = Rect::from_center_size(pos2(rect.max.x - 14.0, rect.center().y), vec2(24.0, 24.0));
        let mut menu_ui = ui.new_child(UiBuilder::new().max_rect(menu_rect));
        let menu = widgets::icon_button_ex(
            &mut menu_ui,
            icons::DOTS_THREE,
            t("kanban.board.column_options"),
            24.0,
            None,
        );
        egui::Popup::menu(&menu).show(|ui| {
            if widgets::menu_item(ui, icons::PENCIL_SIMPLE, t("kanban.board.rename"), false) {
                actions.push(Action::StartRename(lane));
            }
            if widgets::menu_item(ui, icons::PLUS, t("kanban.board.add_card"), false) {
                actions.push(Action::StartAdd(lane));
            }
            let label = if complete {
                t("kanban.board.unmark_complete")
            } else {
                t("kanban.board.mark_cards_complete")
            };
            if widgets::menu_item(ui, icons::CHECK_CIRCLE, label, false) {
                actions.push(Action::ToggleComplete(lane));
            }
            if widgets::menu_item(ui, icons::ARCHIVE, t("kanban.board.archive_done"), false) {
                actions.push(Action::ArchiveDone(lane));
            }
            let label = if collapsed {
                t("kanban.board.expand")
            } else {
                t("kanban.board.collapse")
            };
            if widgets::menu_item(ui, icons::CARET_DOWN, label, false) {
                actions.push(Action::ToggleCollapse(lane));
            }
            ui.separator();
            if widgets::menu_item(ui, icons::TRASH, t("kanban.board.delete_column"), true) {
                actions.push(Action::AskDeleteLane(lane));
            }
        });
        if response.double_clicked() {
            actions.push(Action::StartRename(lane));
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        response
    }

    #[allow(clippy::too_many_arguments)]
    fn lane_ui(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn Host,
        lane: usize,
        height: f32,
        dragging: Option<Drag>,
        pointer: Option<Pos2>,
        card_target: &mut Option<(usize, usize, f32)>,
        actions: &mut Vec<Action>,
    ) -> Rect {
        let palette = Palette::of(ui.ctx());
        let collapsed = self.board.settings.as_ref().is_some_and(|s| s.collapsed(lane));
        let cards = self.board.lanes[lane].cards.clone();
        let (outer, _) = ui.allocate_exact_size(vec2(LANE_WIDTH, height), Sense::hover());
        glass::panel(ui.painter(), outer, 14, palette.well, &palette, false);
        let inner = outer.shrink2(vec2(8.0, 8.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
        let ui = &mut child;
        let clip = ui.clip_rect().intersect(outer);
        ui.set_clip_rect(clip);
        self.lane_header(ui, lane, actions);
        if self.confirm_delete == Some(lane) {
            Frame::new()
                .fill(palette.red_soft)
                .corner_radius(8)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(tn("kanban.board.delete_column_confirm", cards.len() as u64, &[]))
                            .font(theme::medium(12.5))
                            .color(palette.red),
                    );
                    ui.horizontal(|ui| {
                        if widgets::Button::primary(t("kanban.board.delete"))
                            .tint(palette.red)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            actions.push(Action::DeleteLane(lane));
                        }
                        if widgets::Button::new(t("kanban.board.cancel"))
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            actions.push(Action::CancelDeleteLane);
                        }
                    });
                });
        }
        ui.add_space(6.0);
        if collapsed {
            ui.label(
                RichText::new(tn("kanban.board.collapsed_cards", cards.len() as u64, &[]))
                    .font(theme::regular(12.0))
                    .color(palette.text_tertiary),
            );
            return outer;
        }
        let adding_here = self.adding.as_ref().is_some_and(|a| a.0 == lane);
        let footer = if adding_here { 118.0 } else { 34.0 };
        let list_height = (ui.available_height() - footer).max(60.0);
        let mut rects: Vec<(usize, Rect)> = Vec::new();
        let list_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), list_height));
        ScrollArea::vertical()
            .id_salt(("kanban-lane", lane, &self.path))
            .max_height(list_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut visible = 0;
                for (index, card) in cards.iter().enumerate() {
                    if !self.matches(card) {
                        continue;
                    }
                    visible += 1;
                    let rect = self.card_ui(ui, host, lane, index, card, dragging, actions);
                    rects.push((index, rect));
                }
                if visible == 0 {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        let text = if cards.is_empty() {
                            t("kanban.board.no_cards")
                        } else {
                            t("kanban.board.no_cards_in_filter")
                        };
                        ui.label(
                            RichText::new(text)
                                .font(theme::regular(12.0))
                                .color(palette.text_tertiary),
                        );
                    });
                    ui.add_space(8.0);
                }
            });
        if let (Some(Drag::Card(..)), Some(pointer)) = (dragging, pointer)
            && outer.contains(pointer)
        {
            let index = rects
                .iter()
                .find(|(_, r)| pointer.y < r.center().y)
                .map(|(i, _)| *i)
                .unwrap_or(cards.len());
            let y = rects
                .iter()
                .find(|(i, _)| *i == index)
                .map(|(_, r)| r.min.y - 3.0)
                .or_else(|| rects.last().map(|(_, r)| r.max.y + 3.0))
                .unwrap_or(list_rect.min.y + 6.0);
            let y = y.clamp(list_rect.min.y, list_rect.max.y);
            *card_target = Some((lane, index, y));
            ui.painter().line_segment(
                [pos2(inner.min.x + 2.0, y), pos2(inner.max.x - 2.0, y)],
                Stroke::new(2.5, palette.accent),
            );
        }
        ui.add_space(4.0);
        if adding_here {
            self.add_card_ui(ui, actions);
        } else {
            let response = ui.add(
                egui::Label::new(
                    RichText::new(format!("{}  {}", icons::PLUS, t("kanban.board.add_card")))
                        .font(theme::medium(12.5))
                        .color(palette.text_secondary),
                )
                .sense(Sense::click()),
            );
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                actions.push(Action::StartAdd(lane));
            }
        }
        outer
    }

    fn add_card_ui(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let palette = Palette::of(ui.ctx());
        let Some((_, text, focus)) = &mut self.adding else {
            return;
        };
        let id = Id::unique(("kanban-add", &self.path));
        let has_focus = ui.memory(|m| m.has_focus(id));
        if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            actions.push(Action::CommitAdd);
        }
        if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            actions.push(Action::CancelAdd);
        }
        Frame::new()
            .fill(palette.surface)
            .corner_radius(10)
            .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.6)))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let edit = ui.add(
                    TextEdit::multiline(text)
                        .id(id)
                        .hint_text(t("kanban.board.card_title_hint"))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE)
                        .font(theme::regular(13.5)),
                );
                if *focus {
                    edit.request_focus();
                    *focus = false;
                } else if edit.lost_focus() && (ui.input(|i| i.key_pressed(Key::Escape)) || text.trim().is_empty()) {
                    actions.push(Action::CancelAdd);
                }
            });
        ui.horizontal(|ui| {
            if widgets::Button::primary(t("kanban.board.add"))
                .small()
                .show(ui)
                .clicked()
            {
                actions.push(Action::CommitAdd);
            }
            if widgets::icon_button(ui, icons::X, t("kanban.board.cancel_esc")).clicked() {
                actions.push(Action::CancelAdd);
            }
            ui.label(
                RichText::new(t("kanban.board.add_hint"))
                    .font(theme::regular(10.5))
                    .color(palette.text_tertiary),
            );
        });
    }

    fn new_lane_ui(&mut self, ui: &mut Ui, height: f32, actions: &mut Vec<Action>) {
        let palette = Palette::of(ui.ctx());
        let (outer, response) = ui.allocate_exact_size(vec2(LANE_WIDTH, height.min(110.0)), Sense::click());
        match &mut self.new_lane {
            Some((title, focus)) => {
                glass::panel(ui.painter(), outer, 14, palette.well, &palette, false);
                let mut child = ui.new_child(UiBuilder::new().max_rect(outer.shrink(10.0)));
                let id = Id::unique(("kanban-new-lane", &self.path));
                let edit = child.add(
                    TextEdit::singleline(title)
                        .id(id)
                        .hint_text(t("kanban.board.column_name_hint"))
                        .desired_width(f32::INFINITY)
                        .font(theme::semibold(13.5)),
                );
                if *focus {
                    edit.request_focus();
                    *focus = false;
                }
                if edit.lost_focus() {
                    if child.input(|i| i.key_pressed(Key::Escape)) {
                        actions.push(Action::CancelNewLane);
                    } else if child.input(|i| i.key_pressed(Key::Enter)) {
                        actions.push(Action::CommitNewLane);
                    }
                }
                child.add_space(6.0);
                child.horizontal(|ui| {
                    if widgets::Button::primary(t("kanban.board.create_column"))
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::CommitNewLane);
                    }
                    if widgets::Button::new(t("kanban.board.cancel"))
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::CancelNewLane);
                    }
                });
            }
            None => {
                let color = if response.hovered() {
                    palette.fill_strong
                } else {
                    palette.fill
                };
                ui.painter().rect_filled(outer, 14, color);
                ui.painter()
                    .rect_stroke(outer, 14, Stroke::new(1.0, palette.separator), StrokeKind::Inside);
                ui.painter().text(
                    outer.center(),
                    Align2::CENTER_CENTER,
                    format!("{}  {}", icons::PLUS, t("kanban.board.new_column")),
                    theme::medium(13.0),
                    palette.text_secondary,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::StartNewLane);
                }
            }
        }
    }

    fn archive_ui(&mut self, ui: &mut Ui, host: &mut dyn Host, height: f32, actions: &mut Vec<Action>) {
        let palette = Palette::of(ui.ctx());
        let Some(archive) = self.board.archive.clone() else {
            return;
        };
        let (outer, _) = ui.allocate_exact_size(vec2(LANE_WIDTH, height), Sense::hover());
        ui.painter().rect_filled(outer, 14, palette.fill);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(outer.shrink(8.0))
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut child;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::ARCHIVE)
                    .font(theme::regular(14.0))
                    .color(palette.text_secondary),
            );
            ui.label(
                RichText::new(&archive.title)
                    .font(theme::semibold(13.5))
                    .color(palette.text),
            );
            widgets::chip(
                ui,
                &archive.cards.len().to_string(),
                palette.text_secondary,
                palette.fill_strong,
            );
        });
        ui.add_space(6.0);
        ScrollArea::vertical()
            .id_salt(("kanban-archive", &self.path))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (index, card) in archive.cards.iter().enumerate() {
                    if !self.matches(card) {
                        continue;
                    }
                    Frame::new()
                        .fill(palette.glass_surface)
                        .corner_radius(10)
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_opacity(0.75);
                            host.render_markdown(ui, &decorate(&card.text), &self.path);
                            ui.horizontal(|ui| {
                                if widgets::Button::new(t("kanban.board.restore"))
                                    .icon(icons::ARROW_COUNTER_CLOCKWISE)
                                    .small()
                                    .show(ui)
                                    .clicked()
                                {
                                    actions.push(Action::Restore(index));
                                }
                                if widgets::icon_button(ui, icons::TRASH, t("kanban.board.delete")).clicked() {
                                    actions.push(Action::DeleteArchived(index));
                                }
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

impl FileView for BoardView {
    fn ui(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        self.time.refresh(false);
        if self.time.active.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        self.autosave(ui.ctx(), host);
        let mut actions = Vec::new();
        self.header(ui, &mut actions);
        let ctx = ui.ctx().clone();
        let dragging = egui::DragAndDrop::payload::<Drag>(&ctx).map(|d| *d);
        let pointer = ctx.pointer_latest_pos();
        let mut card_target: Option<(usize, usize, f32)> = None;
        let mut lane_rects: Vec<Rect> = Vec::new();
        let height = (ui.available_height() - 6.0).max(200.0);
        ScrollArea::horizontal()
            .id_salt(("kanban-board", &self.path))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for lane in 0..self.board.lanes.len() {
                        let rect = self.lane_ui(
                            ui,
                            host,
                            lane,
                            height - 14.0,
                            dragging,
                            pointer,
                            &mut card_target,
                            &mut actions,
                        );
                        lane_rects.push(rect);
                    }
                    if self.show_archive {
                        self.archive_ui(ui, host, height - 14.0, &mut actions);
                    }
                    self.new_lane_ui(ui, height - 14.0, &mut actions);
                });
            });
        if self.board.lanes.is_empty() && self.new_lane.is_none() {
            widgets::empty_state(
                ui,
                icons::KANBAN,
                t("kanban.board.empty_board"),
                t("kanban.board.empty_board_hint"),
            );
        }
        let mut lane_target: Option<usize> = None;
        if let (Some(Drag::Lane(from)), Some(pointer)) = (dragging, pointer) {
            let index = lane_rects
                .iter()
                .position(|r| pointer.x < r.center().x)
                .unwrap_or(lane_rects.len());
            if index != from && index != from + 1 {
                let x = lane_rects
                    .get(index)
                    .map(|r| r.min.x - 6.0)
                    .or_else(|| lane_rects.last().map(|r| r.max.x + 6.0));
                if let (Some(x), Some(first)) = (x, lane_rects.first()) {
                    let palette = Palette::of(&ctx);
                    ui.painter().line_segment(
                        [pos2(x, first.min.y), pos2(x, first.max.y)],
                        Stroke::new(3.0, palette.accent),
                    );
                }
            }
            lane_target = Some(index);
            if let Some(title) = self.board.lanes.get(from).map(|l| l.title.clone()) {
                ghost(&ctx, pointer, &title, &Palette::of(&ctx));
            }
        }
        if dragging.is_some() && ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(&ctx);
            match dragging {
                Some(Drag::Card(lane, card)) => {
                    if let Some((to_lane, to_index, _)) = card_target
                        && !(to_lane == lane && (to_index == card || to_index == card + 1))
                        && self.board.move_card((lane, card), to_lane, to_index)
                    {
                        self.touch();
                    }
                }
                Some(Drag::Lane(from)) => {
                    if let Some(to) = lane_target
                        && self.board.move_lane(from, to)
                    {
                        self.touch();
                    }
                }
                None => {}
            }
        }
        for action in actions {
            self.apply(action);
        }
        self.run_timer(host);
        if let Some(id) = self.detail.clone() {
            match self.find_card(&id) {
                Some((lane, index)) => {
                    let text = self.board.lanes[lane].cards[index].text.clone();
                    let lane_title = self.board.lanes[lane].title.clone();
                    let tags = sooth_time::card_tags(&text);
                    let title = sooth_time::card_title(&text);
                    match crate::time::detail_sheet(&ctx, &mut self.time, &id, &title, &tags, &lane_title, host) {
                        Some(DetailAction::Close) | Some(DetailAction::OpenRecording(_)) => self.detail = None,
                        Some(DetailAction::Start) => {
                            self.timer = Some(Timer::Start(lane, index));
                            self.run_timer(host);
                        }
                        Some(DetailAction::Stop) => {
                            self.timer = Some(Timer::Stop);
                            self.run_timer(host);
                        }
                        None => {}
                    }
                }
                None => self.detail = None,
            }
        }
        if self.dirty {
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn set_path(&mut self, path: PathBuf) {
        self.time.set_path(&path);
        self.path = path;
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn save(&mut self, host: &mut dyn Host) -> Result<(), String> {
        if let Some((lane, card, text, _)) = self.editing.take()
            && let Some(existing) = self.board.lanes.get_mut(lane).and_then(|l| l.cards.get_mut(card))
            && !text.trim().is_empty()
        {
            existing.text = text.trim().to_string();
            self.dirty = true;
        }
        if !self.dirty {
            return Ok(());
        }
        self.write(host)
    }

    fn file_changed(&mut self, host: &mut dyn Host) {
        if self.dirty {
            return;
        }
        if let Ok(text) = host.read_string(&self.path)
            && text != self.saved_text
        {
            self.board = Board::parse(&text);
            self.saved_text = text;
            self.editing = None;
            self.adding = None;
            self.renaming = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decorates_dates_and_times() {
        let out = decorate("Reunião @{2026-11-26} às @@{14:00} com a@b.com");
        assert!(out.contains(&format!("`{} 2026-11-26`", icons::CALENDAR_BLANK)));
        assert!(out.contains(&format!("`{} 14:00`", icons::CLOCK)));
        assert!(out.ends_with("com a@b.com"));
    }
}
