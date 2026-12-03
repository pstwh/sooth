pub mod board;
mod i18n;
pub mod merge;
pub mod model;
pub mod time;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sooth_api::egui::{
    self, Align2, CursorIcon, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{
    Command, CommandContext, EmbedRequest, FileHandler, FileView, Host, Manifest, MergeOutcome, Plugin, PreviewRequest,
    icons, widgets,
};

use crate::board::BoardView;
use crate::i18n::{t, tf, tn};
use crate::model::Board;

pub const NEW_COMMAND: &str = "kanban:new";

#[derive(Default)]
pub struct KanbanPlugin {
    previews: HashMap<PathBuf, (Option<SystemTime>, Board)>,
    keyed: HashMap<String, Board>,
}

sooth_api::export_plugin!(KanbanPlugin::default());

pub fn new_board_text() -> String {
    Board::new_board(&[
        (t("kanban.lane_todo"), false),
        (t("kanban.lane_doing"), false),
        (t("kanban.lane_done"), true),
    ])
    .serialize()
}

impl KanbanPlugin {
    fn create(&mut self, context: &CommandContext, host: &mut dyn Host) -> Option<PathBuf> {
        let folder = context
            .folder
            .clone()
            .unwrap_or_else(|| host.new_note_folder(context.file.as_deref()));
        let path = host.unique_path(&folder, t("kanban.untitled_board"), "md");
        match host.write(&path, new_board_text().as_bytes()) {
            Ok(()) => Some(path),
            Err(err) => {
                host.error(&tf("kanban.create_failed", &[("error", &err)]));
                None
            }
        }
    }

    fn preview(&mut self, path: &Path, host: &dyn Host) -> Option<&Board> {
        let modified = host.modified(path);
        let stale = self.previews.get(path).is_none_or(|(stamp, _)| *stamp != modified);
        if stale {
            let text = host.read_string(path).ok()?;
            self.previews
                .insert(path.to_path_buf(), (modified, Board::parse(&text)));
        }
        self.previews.get(path).map(|(_, board)| board)
    }
}

fn preview_ui(ui: &mut Ui, board: &Board, title: &str, width: f32) -> egui::Response {
    let palette = Palette::of(ui.ctx());
    let response = Frame::new()
        .fill(palette.well)
        .corner_radius(12)
        .stroke(Stroke::new(1.0, palette.separator))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(width - 20.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::KANBAN)
                        .font(theme::icon_fill(14.0))
                        .color(palette.accent),
                );
                ui.label(RichText::new(title).font(theme::semibold(13.0)).color(palette.text));
                ui.label(
                    RichText::new(tn("kanban.cards", board.total_cards() as u64, &[]))
                        .font(theme::regular(11.5))
                        .color(palette.text_tertiary),
                );
            });
            ui.add_space(6.0);
            egui::ScrollArea::horizontal()
                .id_salt(("kanban-preview", title))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        for lane in &board.lanes {
                            let lane_width = 170.0;
                            let shown = lane.cards.len().min(4);
                            let height = 30.0 + shown as f32 * 26.0 + if lane.cards.len() > shown { 18.0 } else { 0.0 };
                            let (rect, _) = ui.allocate_exact_size(vec2(lane_width, height.max(56.0)), Sense::hover());
                            let painter = ui.painter();
                            painter.rect_filled(rect, 10, palette.fill);
                            widgets::text_truncated(
                                painter,
                                pos2(rect.min.x + 10.0, rect.min.y + 14.0),
                                Align2::LEFT_CENTER,
                                format!("{} · {}", lane.title, lane.cards.len()),
                                theme::semibold(12.0),
                                palette.text_secondary,
                                lane_width - 20.0,
                            );
                            for (index, card) in lane.cards.iter().take(shown).enumerate() {
                                let card_rect = Rect::from_min_size(
                                    pos2(rect.min.x + 6.0, rect.min.y + 28.0 + index as f32 * 26.0),
                                    vec2(lane_width - 12.0, 22.0),
                                );
                                painter.rect_filled(card_rect, 6, palette.surface);
                                painter.rect_stroke(
                                    card_rect,
                                    6,
                                    Stroke::new(1.0, palette.separator.gamma_multiply(0.6)),
                                    StrokeKind::Inside,
                                );
                                let first: String = card.text.lines().next().unwrap_or("").chars().take(60).collect();
                                let color = if card.done() {
                                    palette.text_tertiary
                                } else {
                                    palette.text
                                };
                                let galley = painter.layout_no_wrap(first, theme::regular(11.5), color);
                                painter.with_clip_rect(card_rect.shrink(4.0)).galley(
                                    pos2(card_rect.min.x + 6.0, card_rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    color,
                                );
                            }
                            if lane.cards.len() > shown {
                                painter.text(
                                    pos2(rect.min.x + 10.0, rect.max.y - 10.0),
                                    Align2::LEFT_CENTER,
                                    format!("+{}", lane.cards.len() - shown),
                                    theme::regular(11.0),
                                    palette.text_tertiary,
                                );
                            }
                        }
                    });
                });
        })
        .response;
    response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

impl Plugin for KanbanPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "kanban".into(),
            name: "Kanban".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: t("kanban.description").into(),
            author: "sooth".into(),
        }
    }

    fn file_handlers(&self) -> Vec<FileHandler> {
        vec![FileHandler {
            id: "kanban".into(),
            label: "Kanban".into(),
            icon: icons::KANBAN.into(),
            suffixes: Vec::new(),
            frontmatter_keys: vec!["kanban-plugin".into()],
        }]
    }

    fn open_file(&mut self, _handler: &str, path: &Path, host: &mut dyn Host) -> Option<Box<dyn FileView>> {
        match BoardView::open(path, host) {
            Ok(view) => Some(Box::new(view)),
            Err(err) => {
                host.error(&tf("kanban.open_failed", &[("error", &err)]));
                None
            }
        }
    }

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            id: NEW_COMMAND.into(),
            name: t("kanban.new_board").into(),
            icon: icons::KANBAN.into(),
            shortcut: None,
            in_new_menu: true,
            in_ribbon: true,
        }]
    }

    fn run_command(&mut self, id: &str, context: &CommandContext, host: &mut dyn Host) {
        if id == NEW_COMMAND
            && let Some(path) = self.create(context, host)
        {
            host.open(&path, false);
        }
    }

    fn embed(&mut self, ui: &mut Ui, request: &EmbedRequest, host: &mut dyn Host) -> bool {
        let title = sooth_api::display_name(&request.path);
        let width = request.width.unwrap_or(ui.available_width()).min(ui.available_width());
        let Some(board) = self.preview(&request.path, host).cloned() else {
            return false;
        };
        if preview_ui(ui, &board, &title, width).clicked() {
            host.open(&request.path, false);
        }
        true
    }

    fn merge(
        &mut self,
        path: &Path,
        base: Option<&[u8]>,
        ours: &[u8],
        theirs: &[u8],
        _host: &mut dyn Host,
    ) -> Option<Result<MergeOutcome, String>> {
        let is_markdown = path.to_string_lossy().to_lowercase().ends_with(".md");
        let is_board = model::has_kanban_frontmatter(&String::from_utf8_lossy(ours))
            || model::has_kanban_frontmatter(&String::from_utf8_lossy(theirs));
        (is_markdown && is_board).then(|| merge::merge_bytes(base, ours, theirs))
    }

    fn preview(&mut self, ui: &mut Ui, request: &PreviewRequest, _host: &mut dyn Host) -> bool {
        let text = String::from_utf8_lossy(&request.data);
        if !request.path.to_string_lossy().to_lowercase().ends_with(".md") || !model::has_kanban_frontmatter(&text) {
            return false;
        }
        if self.keyed.len() > 24 {
            self.keyed.clear();
        }
        let board = self
            .keyed
            .entry(request.key.clone())
            .or_insert_with(|| Board::parse(&text))
            .clone();
        let title = sooth_api::display_name(&request.path);
        let width = request.width.min(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt(("kanban-preview", &request.key))
            .max_height(request.max_height)
            .show(ui, |ui| {
                preview_ui(ui, &board, &title, width);
            });
        true
    }

    fn file_event(&mut self, event: &sooth_api::FileEvent, _host: &mut dyn Host) {
        match event {
            sooth_api::FileEvent::Deleted(path) | sooth_api::FileEvent::Modified(path) => {
                self.previews.remove(path);
            }
            sooth_api::FileEvent::Renamed { from, .. } => {
                self.previews.remove(from);
            }
            sooth_api::FileEvent::Created(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_board_is_a_kanban_note() {
        let text = new_board_text();
        assert!(text.starts_with("---\n\nkanban-plugin: board\n\n---\n\n## To do\n\n\n\n## Doing"));
        assert!(text.contains("## Done\n\n**Complete**\n\n\n"));
        assert!(model::has_kanban_frontmatter(&text));
    }
}
