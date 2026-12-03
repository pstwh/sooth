mod i18n;
pub mod images;
pub mod merge;
pub mod model;
pub mod view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sooth_api::egui::{Align2, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use sooth_api::{
    Command, CommandContext, EmbedRequest, FileHandler, FileView, Host, Manifest, MergeOutcome, Plugin, PreviewRequest,
    icons, theme, widgets,
};

use crate::i18n::{t, tf};
use crate::model::{Canvas, NodeKind};
use crate::view::CanvasView;

struct Preview {
    modified: Option<SystemTime>,
    canvas: Result<Canvas, String>,
}

#[derive(Default)]
pub struct CanvasPlugin {
    previews: HashMap<PathBuf, Preview>,
    keyed: HashMap<String, Result<Canvas, String>>,
}

sooth_api::export_plugin!(CanvasPlugin::default());

fn is_canvas(path: &Path) -> bool {
    path.to_string_lossy().to_lowercase().ends_with(".canvas")
}

impl CanvasPlugin {
    fn create(&mut self, context: &CommandContext, host: &mut dyn Host) -> Option<PathBuf> {
        let folder = context.folder.clone().unwrap_or_else(|| host.new_note_folder(None));
        let path = host.unique_path(&folder, t("canvas.untitled"), "canvas");
        match host.write(&path, model::empty_document().as_bytes()) {
            Ok(()) => Some(path),
            Err(err) => {
                host.error(&tf("canvas.create_failed", &[("error", &err)]));
                None
            }
        }
    }

    fn embed_preview(&mut self, ui: &mut Ui, request: &EmbedRequest, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let modified = host.modified(&request.path);
        let stale = self.previews.get(&request.path).is_none_or(|p| p.modified != modified);
        if stale {
            let canvas = host
                .read_string(&request.path)
                .map_err(|e| e.to_string())
                .and_then(|text| Canvas::parse(&text));
            self.previews.insert(request.path.clone(), Preview { modified, canvas });
        }
        let Some(preview) = self.previews.get(&request.path) else {
            return;
        };
        let available = ui.available_width();
        let width = request.width.unwrap_or(available.min(600.0)).min(available).max(80.0);
        let height = request
            .height
            .unwrap_or((width * aspect_of(&preview.canvas) + 24.0).clamp(90.0, 700.0));
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        paint_canvas(ui, rect, &preview.canvas);
        let painter = ui.painter_at(rect);
        painter.text(
            rect.right_top() + vec2(-10.0, 8.0),
            Align2::RIGHT_TOP,
            format!(
                "{} {}",
                icons::SQUARES_FOUR,
                view::file_name(&request.path.to_string_lossy())
            ),
            theme::medium(11.0),
            palette.text_tertiary,
        );
        let response = response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(t("canvas.open_canvas"));
        if response.clicked() {
            host.open(&request.path, ui.input(|i| i.modifiers.command));
        }
    }
}

fn aspect_of(canvas: &Result<Canvas, String>) -> f32 {
    canvas
        .as_ref()
        .ok()
        .and_then(Canvas::bounds)
        .map(|b| b.height() / b.width().max(1.0))
        .unwrap_or(0.5)
}

fn paint_canvas(ui: &Ui, rect: Rect, canvas: &Result<Canvas, String>) {
    let palette = theme::Palette::of(ui.ctx());
    let bounds = canvas.as_ref().ok().and_then(Canvas::bounds);
    let preview_canvas = canvas;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10, palette.well);
    painter.rect_stroke(rect, 10, Stroke::new(1.0, palette.separator), StrokeKind::Inside);
    match preview_canvas {
        Ok(canvas) => match bounds {
            Some(bounds) => {
                let inner = rect.shrink(14.0);
                let scale = (inner.width() / bounds.width()).min(inner.height() / bounds.height());
                let offset = inner.center() - bounds.center() * scale;
                let map = |p: Pos2| pos2(p.x * scale + offset.x, p.y * scale + offset.y);
                let map_rect = |r: Rect| Rect::from_min_max(map(r.min), map(r.max));
                for node in canvas.nodes.iter().filter(|n| n.kind() == NodeKind::Group) {
                    let color = view::node_color(node, &palette);
                    let r = map_rect(node.rect());
                    painter.rect_filled(r, 4, theme::tint(color, 30));
                    painter.rect_stroke(r, 4, Stroke::new(1.0, color), StrokeKind::Inside);
                    if let Some(label) = node.label() {
                        widgets::text_truncated(
                            &painter,
                            r.left_top() + vec2(4.0, 3.0),
                            Align2::LEFT_TOP,
                            label,
                            theme::medium(10.0),
                            palette.text_secondary,
                            r.width() - 8.0,
                        );
                    }
                }
                for edge in &canvas.edges {
                    if let Some((from, _, to, _)) = canvas.edge_endpoints(edge) {
                        painter.line_segment([map(from), map(to)], Stroke::new(1.2, view::edge_color(edge, &palette)));
                    }
                }
                for node in canvas.nodes.iter().filter(|n| n.kind() != NodeKind::Group) {
                    let r = map_rect(node.rect());
                    let color = node.color().and_then(|c| model::color_of(&c));
                    painter.rect_filled(r, 4, palette.surface);
                    if let Some(color) = color {
                        painter.rect_filled(r, 4, theme::tint(color, 40));
                    }
                    painter.rect_stroke(
                        r,
                        4,
                        Stroke::new(1.0, color.unwrap_or(palette.separator)),
                        StrokeKind::Inside,
                    );
                    let label = match node.kind() {
                        NodeKind::Text => view::first_line(&node.text()),
                        NodeKind::File => view::file_name(&node.file().unwrap_or_default()),
                        NodeKind::Link => node.url().unwrap_or_default(),
                        _ => String::new(),
                    };
                    if r.height() > 12.0 && !label.is_empty() {
                        let galley =
                            painter.layout(label, theme::regular(10.5), palette.text, (r.width() - 8.0).max(10.0));
                        painter
                            .with_clip_rect(r.intersect(rect))
                            .galley(r.min + vec2(4.0, 3.0), galley, palette.text);
                    }
                }
            }
            None => {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    t("canvas.empty_canvas"),
                    theme::medium(13.0),
                    palette.text_tertiary,
                );
            }
        },
        Err(err) => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                err,
                theme::medium(12.0),
                palette.red,
            );
        }
    }
}

impl Plugin for CanvasPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "canvas".into(),
            name: "Canvas".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: t("canvas.description").into(),
            author: "sooth".into(),
        }
    }

    fn file_handlers(&self) -> Vec<FileHandler> {
        vec![FileHandler {
            id: "canvas".into(),
            label: "Canvas".into(),
            icon: icons::SQUARES_FOUR.into(),
            suffixes: vec![".canvas".into()],
            frontmatter_keys: Vec::new(),
        }]
    }

    fn open_file(&mut self, handler: &str, path: &Path, host: &mut dyn Host) -> Option<Box<dyn FileView>> {
        if handler != "canvas" || !is_canvas(path) {
            return None;
        }
        Some(Box::new(CanvasView::open(path, host)))
    }

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            id: "canvas:new".into(),
            name: t("canvas.new_canvas").into(),
            icon: icons::SQUARES_FOUR.into(),
            shortcut: None,
            in_new_menu: true,
            in_ribbon: true,
        }]
    }

    fn run_command(&mut self, id: &str, context: &CommandContext, host: &mut dyn Host) {
        if id == "canvas:new"
            && let Some(path) = self.create(context, host)
        {
            host.open(&path, false);
        }
    }

    fn embed(&mut self, ui: &mut Ui, request: &EmbedRequest, host: &mut dyn Host) -> bool {
        if !is_canvas(&request.path) {
            return false;
        }
        self.embed_preview(ui, request, host);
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
        is_canvas(path).then(|| merge::merge_bytes(base, ours, theirs))
    }

    fn preview(&mut self, ui: &mut Ui, request: &PreviewRequest, _host: &mut dyn Host) -> bool {
        if !is_canvas(&request.path) {
            return false;
        }
        if self.keyed.len() > 24 {
            self.keyed.clear();
        }
        let canvas = self
            .keyed
            .entry(request.key.clone())
            .or_insert_with(|| Canvas::parse(&String::from_utf8_lossy(&request.data)));
        let width = request.width.min(ui.available_width()).max(80.0);
        let height = (width * aspect_of(canvas) + 24.0).clamp(90.0, request.max_height.max(90.0));
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if ui.is_rect_visible(rect) {
            paint_canvas(ui, rect, canvas);
        }
        true
    }

    fn file_event(&mut self, event: &sooth_api::FileEvent, _host: &mut dyn Host) {
        match event {
            sooth_api::FileEvent::Modified(path) | sooth_api::FileEvent::Deleted(path) => {
                self.previews.remove(path);
            }
            sooth_api::FileEvent::Renamed { from, .. } => {
                self.previews.remove(from);
            }
            sooth_api::FileEvent::Created(_) => {}
        }
    }
}
