use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use sooth_api::egui::emath::TSTransform;
use sooth_api::egui::epaint::CubicBezierShape;
use sooth_api::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, LayerId, Layout, Margin, Modifiers,
    Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, pos2,
    vec2,
};
use sooth_api::{FileView, Host, icons, theme, widgets};

use crate::i18n::{t, tf};
use crate::images::{self, ImageStore};
use crate::model::{self, Canvas, Edge, Node, NodeKind, Side};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(1000);
const NOTE_RECHECK: Duration = Duration::from_secs(2);
const UNDO_LIMIT: usize = 100;
const MIN_SCALE: f32 = 0.05;
const MAX_SCALE: f32 = 4.0;
const DETAIL_SCALE: f32 = 0.5;

#[derive(Clone)]
enum Drag {
    None,
    Pan,
    Move { ids: Vec<String> },
    Resize { id: String },
    Select { start: Pos2, current: Pos2 },
    Connect { from: String, side: Side, current: Pos2 },
}

#[derive(Clone)]
enum EditTarget {
    Text,
    GroupLabel,
    EdgeLabel,
}

struct Editing {
    id: String,
    target: EditTarget,
    text: String,
    focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerKind {
    Note,
    Media,
}

struct Picker {
    kind: PickerKind,
    query: String,
    files: Vec<PathBuf>,
}

struct NoteCache {
    modified: Option<SystemTime>,
    checked: Instant,
    text: String,
}

#[derive(Clone, PartialEq)]
pub struct History {
    undo: Vec<Canvas>,
    redo: Vec<Canvas>,
}

impl History {
    pub fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn record(&mut self, state: &Canvas) {
        if self.undo.last() == Some(state) {
            return;
        }
        self.undo.push(state.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, current: &mut Canvas) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(current, previous));
        true
    }

    pub fn redo(&mut self, current: &mut Canvas) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(current, next));
        true
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CanvasView {
    path: PathBuf,
    canvas: Canvas,
    loaded_modified: Option<SystemTime>,
    dirty: bool,
    changed_at: Option<Instant>,
    transform: TSTransform,
    needs_fit: bool,
    viewport: Rect,
    selection: Vec<String>,
    selected_edge: Option<String>,
    drag: Drag,
    editing: Option<Editing>,
    history: History,
    images: ImageStore,
    notes: HashMap<String, NoteCache>,
    picker: Option<Picker>,
    error: Option<String>,
    seed: u64,
}

fn open_url(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

pub fn node_color(node: &Node, palette: &theme::Palette) -> Color32 {
    node.color()
        .and_then(|c| model::color_of(&c))
        .unwrap_or(palette.text_tertiary)
}

pub fn edge_color(edge: &Edge, palette: &theme::Palette) -> Color32 {
    edge.color()
        .and_then(|c| model::color_of(&c))
        .unwrap_or(palette.text_secondary)
}

pub fn file_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

pub fn first_line(text: &str) -> String {
    text.lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .take(80)
        .collect()
}

fn section(text: &str, subpath: &str) -> String {
    let wanted = subpath.trim_start_matches('#').trim().to_lowercase();
    if wanted.is_empty() || wanted.starts_with('^') {
        return text.to_string();
    }
    let mut out = Vec::new();
    let mut level = 0usize;
    for line in text.lines() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        let is_heading = hashes > 0 && line[hashes..].starts_with(' ');
        if level > 0 {
            if is_heading && hashes <= level {
                break;
            }
            out.push(line);
        } else if is_heading && line[hashes..].trim().to_lowercase() == wanted {
            level = hashes;
            out.push(line);
        }
    }
    if out.is_empty() {
        text.to_string()
    } else {
        out.join("\n")
    }
}

fn arrowhead(painter: &Painter, tip: Pos2, direction: Vec2, color: Color32, size: f32) {
    let direction = direction.normalized();
    let normal = vec2(-direction.y, direction.x);
    let base = tip - direction * size;
    painter.add(Shape::convex_polygon(
        vec![tip, base + normal * size * 0.5, base - normal * size * 0.5],
        color,
        Stroke::NONE,
    ));
}

pub fn draw_edge(painter: &Painter, canvas: &Canvas, edge: &Edge, color: Color32, width: f32) -> Option<[Pos2; 4]> {
    let (from, from_side, to, to_side) = canvas.edge_endpoints(edge)?;
    let arrow = (width * 5.0).max(8.0);
    let start = if edge.from_arrow() {
        from + from_side.normal() * arrow * 0.8
    } else {
        from
    };
    let end = if edge.to_arrow() {
        to + to_side.normal() * arrow * 0.8
    } else {
        to
    };
    let points = model::bezier(start, from_side, end, to_side);
    painter.add(CubicBezierShape::from_points_stroke(
        points,
        false,
        Color32::TRANSPARENT,
        Stroke::new(width, color),
    ));
    if edge.to_arrow() {
        arrowhead(painter, to, -to_side.normal(), color, arrow);
    }
    if edge.from_arrow() {
        arrowhead(painter, from, -from_side.normal(), color, arrow);
    }
    Some(points)
}

impl CanvasView {
    pub fn open(path: &Path, host: &mut dyn Host) -> Self {
        let mut view = Self {
            path: path.to_path_buf(),
            canvas: Canvas::default(),
            loaded_modified: None,
            dirty: false,
            changed_at: None,
            transform: TSTransform::IDENTITY,
            needs_fit: true,
            viewport: Rect::NOTHING,
            selection: Vec::new(),
            selected_edge: None,
            drag: Drag::None,
            editing: None,
            history: History::new(),
            images: ImageStore::default(),
            notes: HashMap::new(),
            picker: None,
            error: None,
            seed: path.to_string_lossy().len() as u64,
        };
        view.reload(host);
        view
    }

    fn reload(&mut self, host: &dyn Host) {
        match host.read_string(&self.path) {
            Ok(text) => match Canvas::parse(&text) {
                Ok(canvas) => {
                    self.canvas = canvas;
                    self.error = None;
                }
                Err(err) => self.error = Some(err),
            },
            Err(err) => self.error = Some(tf("canvas.view.read_failed", &[("error", &err)])),
        }
        self.loaded_modified = host.modified(&self.path);
        self.dirty = false;
        self.selection.retain(|id| self.canvas.node(id).is_some());
        self.notes.clear();
    }

    fn next_id(&mut self) -> String {
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        loop {
            let id = model::new_id(self.seed);
            if self.canvas.node(&id).is_none() && !self.canvas.edges.iter().any(|e| e.id() == id) {
                return id;
            }
            self.seed = self.seed.wrapping_add(1);
        }
    }

    fn snapshot(&mut self) {
        self.history.record(&self.canvas);
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.changed_at = Some(Instant::now());
    }

    fn scale(&self) -> f32 {
        self.transform.scaling
    }

    fn to_scene(&self, pos: Pos2) -> Pos2 {
        self.transform.inverse() * pos
    }

    fn view_center(&self) -> Pos2 {
        self.to_scene(self.viewport.center())
    }

    fn fit(&mut self) {
        let Some(bounds) = self.canvas.bounds() else {
            self.transform = TSTransform::from_translation(self.viewport.center().to_vec2());
            return;
        };
        let bounds = bounds.expand(60.0);
        let scale = (self.viewport.width() / bounds.width())
            .min(self.viewport.height() / bounds.height())
            .clamp(0.1, 1.0);
        self.transform = TSTransform::new(
            self.viewport.center().to_vec2() - bounds.center().to_vec2() * scale,
            scale,
        );
    }

    fn zoom_at(&mut self, factor: f32, anchor: Pos2) {
        let target = (self.scale() * factor).clamp(MIN_SCALE, MAX_SCALE);
        let factor = target / self.scale();
        self.transform = TSTransform::from_translation(anchor.to_vec2())
            * TSTransform::from_scaling(factor)
            * TSTransform::from_translation(-anchor.to_vec2())
            * self.transform;
    }

    fn top_node_at(&self, point: Pos2, include_groups: bool) -> Option<String> {
        let hit = |kind_is_group: bool| {
            self.canvas
                .nodes
                .iter()
                .rev()
                .filter(|n| (n.kind() == NodeKind::Group) == kind_is_group)
                .find(|n| n.rect().contains(point))
                .map(Node::id)
        };
        hit(false).or_else(|| if include_groups { hit(true) } else { None })
    }

    fn edge_at(&self, point: Pos2) -> Option<String> {
        let tolerance = 8.0 / self.scale();
        self.canvas
            .edges
            .iter()
            .filter_map(|edge| {
                let (from, from_side, to, to_side) = self.canvas.edge_endpoints(edge)?;
                let distance = model::distance_to_bezier(&model::bezier(from, from_side, to, to_side), point);
                (distance <= tolerance).then(|| (edge.id(), distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    fn select(&mut self, id: &str, additive: bool) {
        self.selected_edge = None;
        if additive {
            if let Some(index) = self.selection.iter().position(|s| s == id) {
                self.selection.remove(index);
            } else {
                self.selection.push(id.to_string());
            }
        } else {
            self.selection = vec![id.to_string()];
        }
    }

    fn movable(&self, ids: &[String]) -> Vec<String> {
        let mut out: Vec<String> = ids.to_vec();
        for id in ids {
            if self.canvas.node(id).is_some_and(|n| n.kind() == NodeKind::Group) {
                for inner in self.canvas.contained_in(id) {
                    if !out.contains(&inner) {
                        out.push(inner);
                    }
                }
            }
        }
        out
    }

    fn delete_selection(&mut self) {
        if let Some(edge) = self.selected_edge.take() {
            self.snapshot();
            self.canvas.edges.retain(|e| e.id() != edge);
            self.changed();
            return;
        }
        if self.selection.is_empty() {
            return;
        }
        self.snapshot();
        let ids = std::mem::take(&mut self.selection);
        self.canvas.remove_nodes(&ids);
        self.changed();
    }

    fn duplicate(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot();
        let mut mapping: HashMap<String, String> = HashMap::new();
        let originals: Vec<Node> = self
            .canvas
            .nodes
            .iter()
            .filter(|n| self.selection.contains(&n.id()))
            .cloned()
            .collect();
        let mut created = Vec::new();
        for node in originals {
            let id = self.next_id();
            mapping.insert(node.id(), id.clone());
            let mut copy = node.clone();
            copy.set_id(&id);
            copy.translate(vec2(30.0, 30.0));
            self.canvas.nodes.push(copy);
            created.push(id);
        }
        let edges: Vec<Edge> = self
            .canvas
            .edges
            .iter()
            .filter(|e| mapping.contains_key(&e.from_node()) && mapping.contains_key(&e.to_node()))
            .cloned()
            .collect();
        for edge in edges {
            let id = self.next_id();
            let mut copy = edge.clone();
            copy.set_id(&id);
            copy.rename_endpoints(&mapping[&edge.from_node()], &mapping[&edge.to_node()]);
            self.canvas.edges.push(copy);
        }
        self.selection = created;
        self.changed();
    }

    fn add_node(&mut self, node: Node) -> String {
        self.snapshot();
        let id = node.id();
        if node.kind() == NodeKind::Group {
            self.canvas.nodes.insert(0, node);
        } else {
            self.canvas.nodes.push(node);
        }
        self.selection = vec![id.clone()];
        self.selected_edge = None;
        self.changed();
        id
    }

    fn add_text_at(&mut self, center: Pos2) {
        let id = self.next_id();
        let rect = Rect::from_center_size(center, vec2(250.0, 60.0));
        self.add_node(Node::new_text(&id, "", rect));
        self.start_edit(&id, EditTarget::Text);
    }

    fn add_group(&mut self) {
        let bounds = self
            .selection
            .iter()
            .filter_map(|id| self.canvas.node(id).map(Node::rect))
            .reduce(|a, b| a.union(b));
        let rect = match bounds {
            Some(rect) => rect.expand(40.0),
            None => Rect::from_center_size(self.view_center(), vec2(500.0, 360.0)),
        };
        let id = self.next_id();
        self.add_node(Node::new_group(&id, t("canvas.default_group"), rect));
    }

    fn add_file(&mut self, file: &Path) {
        let path = file.to_string_lossy().replace('\\', "/");
        let size = if path.to_lowercase().ends_with(".md") {
            vec2(400.0, 400.0)
        } else if images::is_image(&path) {
            vec2(400.0, 300.0)
        } else {
            vec2(300.0, 80.0)
        };
        let id = self.next_id();
        let rect = Rect::from_center_size(self.view_center(), size);
        self.add_node(Node::new_file(&id, &path, rect));
    }

    fn set_color(&mut self, color: Option<&str>) {
        self.snapshot();
        if let Some(edge) = self.selected_edge.clone()
            && let Some(edge) = self.canvas.edge_mut(&edge)
        {
            edge.set_color(color);
        }
        for id in self.selection.clone() {
            if let Some(node) = self.canvas.node_mut(&id) {
                node.set_color(color);
            }
        }
        self.changed();
    }

    fn start_edit(&mut self, id: &str, target: EditTarget) {
        let text = match target {
            EditTarget::Text => self.canvas.node(id).map(Node::text),
            EditTarget::GroupLabel => self.canvas.node(id).map(|n| n.label().unwrap_or_default()),
            EditTarget::EdgeLabel => self
                .canvas
                .edges
                .iter()
                .find(|e| e.id() == id)
                .map(|e| e.label().unwrap_or_default()),
        };
        let Some(text) = text else {
            return;
        };
        self.editing = Some(Editing {
            id: id.to_string(),
            target,
            text,
            focus: true,
        });
    }

    fn commit_edit(&mut self) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let current = match editing.target {
            EditTarget::Text => self.canvas.node(&editing.id).map(Node::text),
            EditTarget::GroupLabel => self.canvas.node(&editing.id).map(|n| n.label().unwrap_or_default()),
            EditTarget::EdgeLabel => self
                .canvas
                .edges
                .iter()
                .find(|e| e.id() == editing.id)
                .map(|e| e.label().unwrap_or_default()),
        };
        if current.as_deref() == Some(editing.text.as_str()) || current.is_none() {
            return;
        }
        self.snapshot();
        match editing.target {
            EditTarget::Text => {
                if let Some(node) = self.canvas.node_mut(&editing.id) {
                    node.set_text(&editing.text);
                }
            }
            EditTarget::GroupLabel => {
                if let Some(node) = self.canvas.node_mut(&editing.id) {
                    node.set_label(&editing.text);
                }
            }
            EditTarget::EdgeLabel => {
                if let Some(edge) = self.canvas.edge_mut(&editing.id) {
                    edge.set_label(&editing.text);
                }
            }
        }
        self.changed();
    }

    fn undo(&mut self) {
        self.editing = None;
        if self.history.undo(&mut self.canvas) {
            self.changed();
        }
    }

    fn redo(&mut self) {
        self.editing = None;
        if self.history.redo(&mut self.canvas) {
            self.changed();
        }
    }

    fn handle_keys(&mut self, ui: &Ui, host: &mut dyn Host) {
        let consume = |modifiers: Modifiers, key: Key| ui.ctx().input_mut(|i| i.consume_key(modifiers, key));
        if consume(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || consume(Modifiers::COMMAND, Key::Y) {
            self.redo();
        } else if consume(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if consume(Modifiers::COMMAND, Key::D) {
            self.duplicate();
        }
        if consume(Modifiers::COMMAND, Key::A) {
            self.selection = self.canvas.nodes.iter().map(Node::id).collect();
        }
        if consume(Modifiers::NONE, Key::Delete) || consume(Modifiers::NONE, Key::Backspace) {
            self.delete_selection();
        }
        if consume(Modifiers::NONE, Key::Escape) {
            self.selection.clear();
            self.selected_edge = None;
        }
        if consume(Modifiers::COMMAND, Key::Num0) {
            let center = self.viewport.center();
            self.zoom_at(1.0 / self.scale(), center);
        }
        if consume(Modifiers::SHIFT, Key::Num1) {
            self.fit();
        }
        if consume(Modifiers::NONE, Key::Enter)
            && let [id] = self.selection.as_slice()
            && self.canvas.node(id).is_some_and(|n| n.kind() == NodeKind::Text)
        {
            let id = id.clone();
            self.start_edit(&id, EditTarget::Text);
        }
        if consume(Modifiers::COMMAND, Key::S)
            && let Err(err) = self.save(host)
        {
            host.error(&err);
        }
    }

    fn handle_background(&mut self, ui: &Ui, response: &Response) {
        let (hover, modifiers, middle, space, scroll, zoom) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.modifiers,
                i.pointer.middle_down(),
                i.key_down(Key::Space),
                i.smooth_scroll_delta,
                i.zoom_delta(),
            )
        });
        if ui.rect_contains_pointer(self.viewport) && self.picker.is_none() {
            if zoom != 1.0
                && let Some(anchor) = hover
            {
                self.zoom_at(zoom, anchor);
            } else if scroll != Vec2::ZERO && self.editing.is_none() {
                self.transform.translation += scroll;
            }
        }
        if response.clicked() || response.drag_started() {
            response.request_focus();
            if self.editing.is_some() {
                self.commit_edit();
            }
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let scene = self.to_scene(pos);
            match self.edge_at(scene) {
                Some(edge) => {
                    self.selected_edge = Some(edge.clone());
                    self.selection.clear();
                    self.start_edit(&edge, EditTarget::EdgeLabel);
                }
                None => self.add_text_at(scene),
            }
            return;
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let scene = self.to_scene(pos);
            if !modifiers.shift {
                self.selection.clear();
            }
            self.selected_edge = self.edge_at(scene);
        }
        if response.drag_started() {
            let start = response.interact_pointer_pos().unwrap_or_default();
            self.drag = if modifiers.shift && !middle && !space {
                Drag::Select { start, current: start }
            } else {
                Drag::Pan
            };
        }
        if response.dragged() {
            match &mut self.drag {
                Drag::Pan => self.transform.translation += response.drag_delta(),
                Drag::Select { current, .. } => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        *current = pos;
                    }
                }
                _ => {}
            }
        }
        if response.drag_stopped() {
            if let Drag::Select { start, current } = self.drag.clone() {
                let area = Rect::from_two_pos(self.to_scene(start), self.to_scene(current));
                for node in &self.canvas.nodes {
                    let id = node.id();
                    if area.intersects(node.rect()) && !self.selection.contains(&id) {
                        self.selection.push(id);
                    }
                }
            }
            self.drag = Drag::None;
        }
        if response.hovered() {
            match self.drag {
                Drag::Pan => ui.ctx().set_cursor_icon(CursorIcon::Grabbing),
                _ if space => ui.ctx().set_cursor_icon(CursorIcon::Grab),
                _ => {}
            }
        }
    }

    fn note_text(&mut self, file: &str, host: &dyn Host) -> Option<String> {
        let path = PathBuf::from(file);
        let stale = self
            .notes
            .get(file)
            .is_none_or(|cache| cache.checked.elapsed() > NOTE_RECHECK);
        if stale {
            let modified = host.modified(&path);
            let reload = self.notes.get(file).is_none_or(|cache| cache.modified != modified);
            if reload {
                let text = host.read_string(&path).ok()?;
                self.notes.insert(
                    file.to_string(),
                    NoteCache {
                        modified,
                        checked: Instant::now(),
                        text,
                    },
                );
            } else if let Some(cache) = self.notes.get_mut(file) {
                cache.checked = Instant::now();
            }
        }
        self.notes.get(file).map(|cache| cache.text.clone())
    }

    fn card(&self, painter: &Painter, node: &Node, palette: &theme::Palette, selected: bool) {
        let rect = node.rect();
        let color = node.color().and_then(|c| model::color_of(&c));
        let scale = self.scale();
        let radius = CornerRadius::same(10);
        painter.add(palette.card_shadow().as_shape(rect, radius));
        painter.rect_filled(rect, radius, palette.surface);
        if let Some(color) = color {
            painter.rect_filled(rect, radius, theme::tint(color, if palette.dark { 34 } else { 26 }));
        }
        let border = if selected {
            Stroke::new(2.5 / scale, palette.accent)
        } else {
            Stroke::new(
                (1.5 / scale).max(1.0),
                color.unwrap_or(palette.separator.gamma_multiply(2.0)),
            )
        };
        painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    }

    fn draw_group(&mut self, ui: &mut Ui, node: &Node, palette: &theme::Palette, host: &dyn Host) {
        let rect = node.rect();
        let painter = ui.painter();
        let color = node.color().and_then(|c| model::color_of(&c));
        let base = color.unwrap_or(palette.text_tertiary);
        painter.rect_filled(rect, 14, theme::tint(base, if palette.dark { 22 } else { 18 }));
        if let Some(background) = node.background() {
            let absolute = host.vault_root().join(&background);
            if let Some((texture, natural)) = self.images.get(&background, absolute, ui.ctx()) {
                let uv = images::cover_uv(rect, natural);
                ui.painter().image(
                    texture,
                    rect,
                    uv,
                    Color32::from_white_alpha(if palette.dark { 160 } else { 200 }),
                );
            }
        }
        let selected = self.selection.contains(&node.id());
        let stroke = if selected {
            Stroke::new(2.5 / self.scale(), palette.accent)
        } else {
            Stroke::new((1.5 / self.scale()).max(1.0), base.gamma_multiply(0.8))
        };
        ui.painter().rect_stroke(rect, 14, stroke, StrokeKind::Inside);
        if let Some(label) = node.label().filter(|l| !l.is_empty()) {
            let size = (16.0 / self.scale().max(0.35)).min(48.0);
            let galley = ui
                .painter()
                .layout_no_wrap(label, theme::semibold(size), Color32::WHITE);
            let tab = Rect::from_min_size(
                rect.left_top() - vec2(0.0, galley.size().y + 10.0),
                galley.size() + vec2(16.0, 8.0),
            );
            ui.painter().rect_filled(tab, 6, base);
            ui.painter().galley(tab.min + vec2(8.0, 4.0), galley, Color32::WHITE);
        }
    }

    fn draw_node_content(&mut self, ui: &mut Ui, node: &Node, palette: &theme::Palette, host: &mut dyn Host) {
        let rect = node.rect();
        let scale = self.scale();
        let detail = scale >= DETAIL_SCALE;
        let clip = rect.intersect(ui.clip_rect());
        let editing = self
            .editing
            .as_ref()
            .is_some_and(|e| e.id == node.id() && matches!(e.target, EditTarget::Text));
        match node.kind() {
            NodeKind::Text => {
                if editing {
                    return;
                }
                let text = node.text();
                if !detail || text.len() > 20_000 {
                    self.simple_label(ui.painter(), rect, &first_line(&text), palette);
                    return;
                }
                let mut child = ui.new_child(
                    UiBuilder::new()
                        .max_rect(rect.shrink(14.0))
                        .layout(Layout::top_down(Align::Min)),
                );
                child.set_clip_rect(clip.shrink(2.0));
                host.render_markdown(&mut child, &text, &self.path);
            }
            NodeKind::File => {
                let file = node.file().unwrap_or_default();
                let lower = file.to_lowercase();
                if lower.ends_with(".md") {
                    let title_size = (13.0 / scale.max(0.4)).min(40.0);
                    ui.painter().text(
                        rect.left_top() - vec2(0.0, 6.0),
                        Align2::LEFT_BOTTOM,
                        file_name(&file),
                        theme::medium(title_size),
                        palette.text_secondary,
                    );
                    let text = self.note_text(&file, &*host);
                    match text {
                        Some(text) => {
                            let shown = match node.subpath() {
                                Some(subpath) => section(&text, &subpath),
                                None => text,
                            };
                            if !detail || shown.len() > 40_000 {
                                self.simple_label(ui.painter(), rect, &first_line(&shown), palette);
                            } else {
                                let mut child = ui.new_child(
                                    UiBuilder::new()
                                        .max_rect(rect.shrink(16.0))
                                        .layout(Layout::top_down(Align::Min)),
                                );
                                child.set_clip_rect(clip.shrink(2.0));
                                host.render_markdown(&mut child, &shown, Path::new(&file));
                            }
                        }
                        None => self.missing(ui.painter(), rect, &file, palette),
                    }
                } else if images::is_image(&file) {
                    let absolute = host.vault_root().join(&file);
                    match self.images.get(&file, absolute, ui.ctx()) {
                        Some((texture, natural)) => {
                            let target = images::fit_rect(rect.shrink(2.0), natural);
                            ui.painter().image(
                                texture,
                                target,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None if self.images.failed(&file) => self.missing(ui.painter(), rect, &file, palette),
                        None => self.simple_label(ui.painter(), rect, "…", palette),
                    }
                } else {
                    let icon = if lower.ends_with(".canvas") {
                        icons::SQUARES_FOUR
                    } else if lower.ends_with(".pdf") {
                        icons::FILE_PDF
                    } else {
                        icons::FILE
                    };
                    self.icon_card(ui.painter(), rect, icon, &file_name(&file), &file, palette);
                }
            }
            NodeKind::Link => {
                let url = node.url().unwrap_or_default();
                let host_name = url
                    .split("://")
                    .nth(1)
                    .unwrap_or(&url)
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                self.icon_card(ui.painter(), rect, icons::GLOBE, &host_name, &url, palette);
            }
            NodeKind::Group | NodeKind::Other => {}
        }
    }

    fn simple_label(&self, painter: &Painter, rect: Rect, text: &str, palette: &theme::Palette) {
        let size = (14.0 / self.scale().max(0.08)).min(rect.height() * 0.4).max(6.0);
        let galley = painter.layout(text.to_string(), theme::medium(size), palette.text, rect.width() - 16.0);
        painter.with_clip_rect(rect.intersect(painter.clip_rect())).galley(
            rect.left_top() + vec2(8.0, 8.0),
            galley,
            palette.text,
        );
    }

    fn missing(&self, painter: &Painter, rect: Rect, file: &str, palette: &theme::Palette) {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!(
                "{} {}",
                icons::FILE_DASHED,
                tf("canvas.view.file_missing", &[("name", &file_name(file))])
            ),
            theme::regular(13.0),
            palette.text_tertiary,
        );
    }

    fn icon_card(
        &self,
        painter: &Painter,
        rect: Rect,
        icon: &str,
        title: &str,
        detail: &str,
        palette: &theme::Palette,
    ) {
        let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        let size = (rect.height() * 0.35).clamp(14.0, 40.0);
        painter.text(
            rect.left_center() + vec2(14.0 + size / 2.0, 0.0),
            Align2::CENTER_CENTER,
            icon,
            theme::regular(size),
            palette.accent,
        );
        let x = rect.min.x + 24.0 + size;
        widgets::text_truncated(
            &painter,
            pos2(x, rect.center().y - 2.0),
            Align2::LEFT_BOTTOM,
            title,
            theme::semibold(14.0),
            palette.text,
            rect.max.x - x - 8.0,
        );
        widgets::text_truncated(
            &painter,
            pos2(x, rect.center().y + 2.0),
            Align2::LEFT_TOP,
            detail,
            theme::regular(11.5),
            palette.text_tertiary,
            rect.max.x - x - 8.0,
        );
    }

    fn node_interactions(&mut self, ui: &mut Ui, node: &Node, host: &mut dyn Host) {
        let id = node.id();
        let rect = node.rect();
        let kind = node.kind();
        let hit = if kind == NodeKind::Group {
            let edge = 12.0 / self.scale();
            let label_height = 34.0 / self.scale().max(0.35);
            vec![
                Rect::from_min_max(rect.min - vec2(0.0, label_height), pos2(rect.max.x, rect.min.y + edge)),
                Rect::from_min_max(pos2(rect.min.x, rect.max.y - edge), rect.max),
                Rect::from_min_max(rect.min, pos2(rect.min.x + edge, rect.max.y)),
                Rect::from_min_max(pos2(rect.max.x - edge, rect.min.y), rect.max),
            ]
        } else {
            vec![rect]
        };
        let modifiers = ui.input(|i| i.modifiers);
        let space = ui.input(|i| i.key_down(Key::Space) || i.pointer.middle_down());
        for (index, area) in hit.into_iter().enumerate() {
            let response = ui.interact(
                area,
                Id::unique(("canvas-node", &self.path, &id, index)),
                Sense::click_and_drag(),
            );
            if response.hovered() && matches!(self.drag, Drag::None) {
                ui.ctx()
                    .set_cursor_icon(if space { CursorIcon::Grab } else { CursorIcon::Move });
            }
            if response.clicked() || response.drag_started() {
                if self.editing.as_ref().is_some_and(|e| e.id != id) {
                    self.commit_edit();
                }
                ui.ctx().memory_mut(|m| m.request_focus(self.background_id()));
            }
            if response.double_clicked() {
                match kind {
                    NodeKind::Text => self.start_edit(&id, EditTarget::Text),
                    NodeKind::Group => self.start_edit(&id, EditTarget::GroupLabel),
                    NodeKind::File => {
                        if let Some(file) = node.file() {
                            host.open(Path::new(&file), modifiers.command);
                        }
                    }
                    NodeKind::Link => {
                        if let Some(url) = node.url() {
                            open_url(&url);
                        }
                    }
                    NodeKind::Other => {}
                }
                continue;
            }
            if response.clicked() {
                if modifiers.command
                    && kind == NodeKind::File
                    && let Some(file) = node.file()
                {
                    host.open(Path::new(&file), true);
                }
                self.select(&id, modifiers.shift);
            }
            if response.drag_started() {
                if space {
                    self.drag = Drag::Pan;
                } else {
                    if !self.selection.contains(&id) {
                        self.select(&id, modifiers.shift);
                    }
                    self.snapshot();
                    let ids = self.movable(&self.selection.clone());
                    self.drag = Drag::Move { ids };
                }
            }
            if response.dragged() {
                match &self.drag {
                    Drag::Move { ids } => {
                        let delta = response.drag_delta();
                        if delta != Vec2::ZERO {
                            for target in ids.clone() {
                                if let Some(node) = self.canvas.node_mut(&target) {
                                    node.translate(delta);
                                }
                            }
                            self.changed();
                        }
                    }
                    Drag::Pan => {
                        self.transform.translation += response.drag_delta() * self.scale();
                    }
                    _ => {}
                }
            }
            if response.drag_stopped() {
                self.drag = Drag::None;
            }
            egui::Popup::context_menu(&response).show(|ui| {
                if widgets::menu_item(ui, icons::COPY, t("canvas.view.duplicate"), false) {
                    if !self.selection.contains(&id) {
                        self.select(&id, false);
                    }
                    self.duplicate();
                }
                if kind == NodeKind::File
                    && let Some(file) = node.file()
                    && widgets::menu_item(ui, icons::ARROW_SQUARE_OUT, t("canvas.view.open_file"), false)
                {
                    host.open(Path::new(&file), true);
                }
                if widgets::menu_item(ui, icons::TRASH, t("canvas.view.delete"), true) {
                    if !self.selection.contains(&id) {
                        self.select(&id, false);
                    }
                    self.delete_selection();
                }
            });
        }
    }

    fn handles(&mut self, ui: &mut Ui, palette: &theme::Palette, hovered: Option<String>) {
        let scale = self.scale();
        let mut targets: Vec<String> = self.selection.clone();
        if let Some(hovered) = hovered
            && !targets.contains(&hovered)
        {
            targets.push(hovered);
        }
        if let Drag::Connect { from, .. } = &self.drag
            && !targets.contains(from)
        {
            targets.push(from.clone());
        }
        if matches!(self.drag, Drag::Move { .. } | Drag::Pan) {
            return;
        }
        for id in targets {
            let Some(rect) = self.canvas.node(&id).map(Node::rect) else {
                continue;
            };
            let selected = self.selection.contains(&id);
            if selected {
                let size = 12.0 / scale;
                let handle = Rect::from_center_size(rect.right_bottom(), vec2(size, size));
                let response = ui.interact(handle, Id::unique(("canvas-resize", &self.path, &id)), Sense::drag());
                ui.painter().rect_filled(handle.shrink(2.0 / scale), 2, palette.accent);
                if response.hovered() || response.dragged() {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                }
                if response.drag_started() {
                    self.snapshot();
                    self.drag = Drag::Resize { id: id.clone() };
                }
                if response.dragged()
                    && matches!(&self.drag, Drag::Resize { id: current } if *current == id)
                    && let Some(node) = self.canvas.node_mut(&id)
                {
                    let current = node.rect();
                    let delta = response.drag_delta();
                    node.set_rect(Rect::from_min_size(
                        current.min,
                        vec2(
                            (current.width() + delta.x).max(40.0),
                            (current.height() + delta.y).max(30.0),
                        ),
                    ));
                    self.changed();
                }
                if response.drag_stopped() {
                    self.drag = Drag::None;
                }
            }
            for side in Side::ALL {
                let anchor = side.anchor(rect) + side.normal() * (10.0 / scale);
                let radius = 5.0 / scale;
                let area = Rect::from_center_size(anchor, Vec2::splat(radius * 3.4));
                let response = ui.interact(
                    area,
                    Id::unique(("canvas-connect", &self.path, &id, side.as_str())),
                    Sense::drag(),
                );
                let active = response.hovered() || response.dragged();
                ui.painter().circle(
                    anchor,
                    if active { radius * 1.4 } else { radius },
                    palette.surface,
                    Stroke::new(1.5 / scale, palette.accent),
                );
                if active {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                }
                if response.drag_started() {
                    self.drag = Drag::Connect {
                        from: id.clone(),
                        side,
                        current: anchor,
                    };
                }
                if response.dragged()
                    && let Drag::Connect { current, from, .. } = &mut self.drag
                    && *from == id
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    *current = pos;
                }
                if response.drag_stopped()
                    && let Drag::Connect { from, side, current } = self.drag.clone()
                {
                    self.drag = Drag::None;
                    self.finish_connect(&from, side, current);
                }
            }
        }
    }

    fn finish_connect(&mut self, from: &str, side: Side, point: Pos2) {
        let target = self.top_node_at(point, true).filter(|t| t != from);
        self.snapshot();
        let (to, to_side) = match target {
            Some(to) => {
                let rect = self.canvas.node(&to).map(Node::rect).unwrap_or(Rect::NOTHING);
                let from_rect = self.canvas.node(from).map(Node::rect).unwrap_or(rect);
                let side = if rect.shrink(rect.size().min_elem() * 0.2).contains(point) {
                    model::auto_sides(from_rect, rect).1
                } else {
                    model::nearest_side(rect, point)
                };
                (to, side)
            }
            None => {
                let id = self.next_id();
                let size = vec2(250.0, 60.0);
                let to_side = match side {
                    Side::Top => Side::Bottom,
                    Side::Bottom => Side::Top,
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                let center = point - to_side.normal() * (size.dot(to_side.normal().abs()) / 2.0);
                self.canvas
                    .nodes
                    .push(Node::new_text(&id, "", Rect::from_center_size(center, size)));
                self.selection = vec![id.clone()];
                self.editing = Some(Editing {
                    id: id.clone(),
                    target: EditTarget::Text,
                    text: String::new(),
                    focus: true,
                });
                (id, to_side)
            }
        };
        let edge_id = self.next_id();
        self.canvas.edges.push(Edge::new(&edge_id, from, side, &to, to_side));
        self.changed();
    }

    fn background_id(&self) -> Id {
        Id::unique(("canvas-background", &self.path))
    }

    fn edit_overlay(&mut self, ui: &mut Ui, palette: &theme::Palette) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        let rect = match editing.target {
            EditTarget::Text => self.canvas.node(&editing.id).map(Node::rect),
            EditTarget::GroupLabel => self
                .canvas
                .node(&editing.id)
                .map(|n| Rect::from_min_size(n.rect().min - vec2(0.0, 44.0), vec2(n.rect().width().min(320.0), 36.0))),
            EditTarget::EdgeLabel => self
                .canvas
                .edges
                .iter()
                .find(|e| e.id() == editing.id)
                .and_then(|e| self.canvas.edge_endpoints(e))
                .map(|(from, fs, to, ts)| {
                    Rect::from_center_size(
                        model::bezier_point(&model::bezier(from, fs, to, ts), 0.5),
                        vec2(200.0, 34.0),
                    )
                }),
        };
        let Some(rect) = rect else {
            self.editing = None;
            return;
        };
        let editing = self.editing.as_mut().expect("editing");
        let multiline = matches!(editing.target, EditTarget::Text);
        let id = Id::unique(("canvas-edit", &self.path, &editing.id));
        let escape = ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            || ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        ui.painter().rect_filled(rect, 10, palette.surface);
        ui.painter().rect_stroke(
            rect,
            10,
            Stroke::new(2.0 / self.transform.scaling, palette.accent),
            StrokeKind::Inside,
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.shrink(10.0))
                .layout(Layout::top_down(Align::Min)),
        );
        let edit = if multiline {
            TextEdit::multiline(&mut editing.text)
                .desired_rows(3)
                .desired_width(rect.width() - 20.0)
                .font(theme::regular(14.5))
        } else {
            TextEdit::singleline(&mut editing.text)
                .desired_width(rect.width() - 20.0)
                .font(theme::semibold(14.0))
        };
        let response = child.add(edit.id(id).frame(Frame::NONE).margin(Margin::ZERO));
        if editing.focus {
            response.request_focus();
            editing.focus = false;
        }
        let submit_line = !multiline && response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if escape || submit_line || (response.lost_focus() && !response.has_focus()) {
            self.commit_edit();
        }
    }

    fn draw_edges(&self, painter: &Painter, palette: &theme::Palette) {
        let scale = self.scale();
        for edge in &self.canvas.edges {
            let selected = self.selected_edge.as_deref() == Some(edge.id().as_str());
            let color = if selected {
                palette.accent
            } else {
                edge_color(edge, palette)
            };
            let width = if selected { 3.0 } else { 2.0 } / scale.clamp(0.5, 1.5);
            let Some(points) = draw_edge(painter, &self.canvas, edge, color, width) else {
                continue;
            };
            let editing = self.editing.as_ref().is_some_and(|e| e.id == edge.id());
            if let Some(label) = edge.label()
                && !editing
            {
                let mid = model::bezier_point(&points, 0.5);
                let galley = painter.layout_no_wrap(label, theme::medium(13.0), palette.text);
                let rect = Rect::from_center_size(mid, galley.size() + vec2(14.0, 8.0));
                painter.rect_filled(rect, 6, palette.surface);
                painter.rect_stroke(rect, 6, Stroke::new(1.0, color.gamma_multiply(0.6)), StrokeKind::Inside);
                painter.galley(rect.min + vec2(7.0, 4.0), galley, palette.text);
            }
        }
        if let Drag::Connect { from, side, current } = &self.drag
            && let Some(rect) = self.canvas.node(from).map(Node::rect)
        {
            let start = side.anchor(rect);
            let target_side = model::nearest_side(Rect::from_center_size(*current, Vec2::splat(1.0)), start);
            let points = model::bezier(start, *side, *current, target_side);
            painter.add(CubicBezierShape::from_points_stroke(
                points,
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.0 / scale, palette.accent),
            ));
        }
    }

    fn draw_grid(&self, painter: &Painter, area: Rect, palette: &theme::Palette) {
        let mut spacing = 20.0 * self.scale();
        while spacing < 12.0 {
            spacing *= 2.0;
        }
        let offset = self.transform.translation;
        let start_x = area.min.x + (offset.x - area.min.x).rem_euclid(spacing);
        let start_y = area.min.y + (offset.y - area.min.y).rem_euclid(spacing);
        let color = if palette.dark {
            Color32::from_white_alpha(18)
        } else {
            Color32::from_black_alpha(22)
        };
        let mut y = start_y;
        let mut count = 0;
        while y < area.max.y && count < 20_000 {
            let mut x = start_x;
            while x < area.max.x {
                painter.circle_filled(pos2(x, y), 1.0, color);
                x += spacing;
                count += 1;
            }
            y += spacing;
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, area: Rect, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let has_selection = !self.selection.is_empty() || self.selected_edge.is_some();
        let width = if has_selection { 520.0 } else { 196.0 };
        let rect = Rect::from_center_size(pos2(area.center().x, area.bottom() - 34.0), vec2(width, 44.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(12))
            .shadow(palette.lift_shadow())
            .stroke(Stroke::new(1.0, palette.separator))
            .inner_margin(Margin::symmetric(8, 6))
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if widgets::icon_button_ex(ui, icons::NOTE, t("canvas.view.add_card"), 30.0, None).clicked() {
                    let center = self.view_center();
                    self.add_text_at(center);
                }
                if widgets::icon_button_ex(ui, icons::FILE_TEXT, t("canvas.view.add_note"), 30.0, None).clicked() {
                    self.picker = Some(Picker {
                        kind: PickerKind::Note,
                        query: String::new(),
                        files: Vec::new(),
                    });
                }
                if widgets::icon_button_ex(ui, icons::IMAGE, t("canvas.view.add_media"), 30.0, None).clicked() {
                    self.picker = Some(Picker {
                        kind: PickerKind::Media,
                        query: String::new(),
                        files: Vec::new(),
                    });
                }
                if widgets::icon_button_ex(ui, icons::SELECTION, t("canvas.view.group"), 30.0, None).clicked() {
                    self.add_group();
                }
                let (icon, tip, color) = if self.dirty {
                    (icons::FLOPPY_DISK, t("canvas.view.save_now"), palette.orange)
                } else {
                    (icons::CHECK_CIRCLE, t("canvas.view.saved"), palette.green)
                };
                if widgets::icon_button_ex(ui, icon, tip, 30.0, Some(color)).clicked()
                    && let Err(err) = self.save(host)
                {
                    host.error(&err);
                }
                if !has_selection {
                    return;
                }
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 24.0), Sense::hover());
                ui.painter()
                    .vline(sep.center().x, sep.y_range(), Stroke::new(1.0, palette.separator));
                let current = self
                    .selection
                    .first()
                    .and_then(|id| self.canvas.node(id))
                    .and_then(Node::color)
                    .or_else(|| {
                        self.selected_edge
                            .as_ref()
                            .and_then(|id| self.canvas.edges.iter().find(|e| e.id() == *id))
                            .and_then(Edge::color)
                    });
                let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                ui.painter()
                    .circle_stroke(rect.center(), 9.0, Stroke::new(1.5, palette.text_tertiary));
                ui.painter().line_segment(
                    [rect.center() + vec2(-6.0, 6.0), rect.center() + vec2(6.0, -6.0)],
                    Stroke::new(1.5, palette.text_tertiary),
                );
                if current.is_none() {
                    ui.painter()
                        .circle_stroke(rect.center(), 12.0, Stroke::new(2.0, palette.accent));
                }
                if response
                    .on_hover_text(t("canvas.view.no_color"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.set_color(None);
                }
                for (key, _) in model::PRESETS {
                    let color = model::color_of(key).unwrap_or(palette.accent);
                    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    ui.painter().circle_filled(rect.center(), 9.0, color);
                    if current.as_deref() == Some(key) {
                        ui.painter()
                            .circle_stroke(rect.center(), 12.0, Stroke::new(2.0, palette.accent));
                    }
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.set_color(Some(key));
                    }
                }
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 24.0), Sense::hover());
                ui.painter()
                    .vline(sep.center().x, sep.y_range(), Stroke::new(1.0, palette.separator));
                if widgets::icon_button_ex(ui, icons::COPY, t("canvas.view.duplicate_shortcut"), 30.0, None).clicked() {
                    self.duplicate();
                }
                if widgets::icon_button_ex(
                    ui,
                    icons::TRASH,
                    t("canvas.view.delete_shortcut"),
                    30.0,
                    Some(palette.red),
                )
                .clicked()
                {
                    self.delete_selection();
                }
            });
    }

    fn zoom_controls(&mut self, ui: &mut Ui, area: Rect) {
        let palette = theme::Palette::of(ui.ctx());
        let rect = Rect::from_min_size(area.right_top() + vec2(-228.0, 12.0), vec2(216.0, 38.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(10))
            .shadow(palette.card_shadow())
            .stroke(Stroke::new(1.0, palette.separator))
            .inner_margin(Margin::symmetric(6, 4))
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if widgets::icon_button(ui, icons::MAGNIFYING_GLASS_MINUS, t("canvas.view.zoom_out")).clicked() {
                    self.zoom_at(1.0 / 1.2, self.viewport.center());
                }
                let label = format!("{:.0}%", self.scale() * 100.0);
                if ui
                    .add(
                        egui::Label::new(RichText::new(label).font(theme::mono(12.0)).color(palette.text))
                            .sense(Sense::click()),
                    )
                    .on_hover_text(t("canvas.view.zoom_reset"))
                    .clicked()
                {
                    self.zoom_at(1.0 / self.scale(), self.viewport.center());
                }
                if widgets::icon_button(ui, icons::MAGNIFYING_GLASS_PLUS, t("canvas.view.zoom_in")).clicked() {
                    self.zoom_at(1.2, self.viewport.center());
                }
                if widgets::icon_button(ui, icons::CORNERS_OUT, t("canvas.view.zoom_fit")).clicked() {
                    self.fit();
                }
                if widgets::icon_button(ui, icons::ARROW_U_UP_LEFT, t("canvas.view.undo")).clicked() {
                    self.undo();
                }
                if widgets::icon_button(ui, icons::ARROW_U_UP_RIGHT, t("canvas.view.redo")).clicked() {
                    self.redo();
                }
            });
    }

    fn picker_ui(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.files.is_empty() {
            let kind = picker.kind;
            picker.files = host
                .files()
                .into_iter()
                .filter(|p| {
                    let lower = p.to_string_lossy().to_lowercase();
                    match kind {
                        PickerKind::Note => lower.ends_with(".md"),
                        PickerKind::Media => !lower.ends_with(".md"),
                    }
                })
                .collect();
            picker.files.sort();
        }
        let palette = theme::Palette::of(ui.ctx());
        let mut chosen: Option<PathBuf> = None;
        let mut close = false;
        let title = match picker.kind {
            PickerKind::Note => t("canvas.view.picker_note_title"),
            PickerKind::Media => t("canvas.view.picker_media_title"),
        };
        let modal = egui::Modal::new(Id::unique(("canvas-picker", &self.path))).show(ui.ctx(), |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new(title).font(theme::bold(17.0)).color(palette.text));
            ui.add_space(6.0);
            let picker = self.picker.as_mut().expect("picker");
            let field = widgets::search_field(
                ui,
                "canvas-picker-search",
                &mut picker.query,
                t("canvas.view.search_vault"),
                480.0,
            );
            field.request_focus();
            ui.add_space(6.0);
            let mut matches: Vec<(i64, &PathBuf)> = picker
                .files
                .iter()
                .filter_map(|p| fuzzy(&p.to_string_lossy(), &picker.query).map(|s| (s, p)))
                .collect();
            matches.sort_by_key(|m| std::cmp::Reverse(m.0));
            if ui.input(|i| i.key_pressed(Key::Enter))
                && let Some((_, first)) = matches.first()
            {
                chosen = Some((*first).clone());
            }
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                if matches.is_empty() {
                    widgets::empty_state(ui, icons::MAGNIFYING_GLASS, t("canvas.view.nothing_found"), "");
                }
                for (_, path) in matches.into_iter().take(200) {
                    let text = path.to_string_lossy().to_string();
                    let icon = if images::is_image(&text) {
                        icons::FILE_IMAGE
                    } else if text.ends_with(".md") {
                        icons::FILE_TEXT
                    } else {
                        icons::FILE
                    };
                    if widgets::menu_item(ui, icon, &text, false) {
                        chosen = Some(path.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::Button::new(t("canvas.view.cancel")).show(ui).clicked() {
                    close = true;
                }
            });
        });
        if modal.should_close() {
            close = true;
        }
        if let Some(path) = chosen {
            self.picker = None;
            self.add_file(&path);
        } else if close {
            self.picker = None;
        }
    }

    fn autosave(&mut self, host: &mut dyn Host) {
        if self.dirty
            && self.editing.is_none()
            && matches!(self.drag, Drag::None)
            && self.changed_at.is_some_and(|t| t.elapsed() >= AUTOSAVE_DELAY)
            && let Err(err) = self.save(host)
        {
            self.error = Some(err);
        }
    }
}

pub fn fuzzy(candidate: &str, query: &str) -> Option<i64> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let lower = candidate.to_lowercase();
    if let Some(pos) = lower.find(&query) {
        return Some(10_000 - pos as i64 - lower.len() as i64);
    }
    let mut chars = lower.chars();
    let mut score = 0;
    for wanted in query.chars().filter(|c| !c.is_whitespace()) {
        let mut found = false;
        for c in chars.by_ref() {
            score += 1;
            if c == wanted {
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }
    Some(1_000 - score)
}

impl FileView for CanvasView {
    fn ui(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let area = ui.available_rect_before_wrap();
        let ctx = ui.ctx().clone();
        self.viewport = area;
        self.images.poll(&ctx);
        if let Some(err) = self.error.clone()
            && self.canvas.nodes.is_empty()
            && !self.dirty
        {
            let mut retry = false;
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                widgets::empty_state(ui, icons::WARNING, t("canvas.view.open_failed"), &err);
                ui.vertical_centered(|ui| {
                    if widgets::Button::new(t("canvas.view.retry")).show(ui).clicked() {
                        retry = true;
                    }
                });
            });
            if retry {
                self.reload(host);
            }
            return;
        }
        if self.needs_fit && area.width() > 10.0 {
            self.fit();
            self.needs_fit = false;
        }
        let background = ui.interact(area, self.background_id(), Sense::click_and_drag());
        ui.allocate_rect(area, Sense::hover());
        let outer = ui.painter_at(area);
        outer.rect_filled(area, 0, palette.well);
        self.draw_grid(&outer, area, &palette);
        let focused = ctx.memory(|m| m.has_focus(background.id))
            || (ctx.memory(|m| m.focused().is_none()) && ui.rect_contains_pointer(area));
        if self.editing.is_none() && self.picker.is_none() && focused {
            self.handle_keys(ui, host);
        }
        self.handle_background(ui, &background);
        let layer = LayerId::new(ui.layer_id().order, Id::unique(("canvas-layer", &self.path)));
        ctx.set_sublayer(ui.layer_id(), layer);
        ctx.set_transform_layer(layer, self.transform);
        let visible = self.transform.inverse() * area.intersect(ui.clip_rect());
        let mut scene = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(visible));
        scene.set_clip_rect(visible);
        let hover_scene = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| area.contains(*p))
            .map(|p| self.to_scene(p));
        let hovered = hover_scene.and_then(|p| self.top_node_at(p, false));
        let nodes = self.canvas.nodes.clone();
        for node in nodes.iter().filter(|n| n.kind() == NodeKind::Group) {
            if node.rect().expand(60.0).intersects(visible) {
                self.draw_group(&mut scene, node, &palette, &*host);
                self.node_interactions(&mut scene, node, host);
            }
        }
        self.draw_edges(scene.painter(), &palette);
        for node in nodes.iter().filter(|n| n.kind() != NodeKind::Group) {
            if !node.rect().expand(20.0).intersects(visible) {
                continue;
            }
            let selected = self.selection.contains(&node.id());
            let is_image = node.kind() == NodeKind::File && node.file().is_some_and(|f| images::is_image(&f));
            if !is_image || selected {
                self.card(scene.painter(), node, &palette, selected);
            }
            self.draw_node_content(&mut scene, node, &palette, host);
            self.node_interactions(&mut scene, node, host);
        }
        self.handles(&mut scene, &palette, hovered);
        self.edit_overlay(&mut scene, &palette);
        if let Drag::Select { start, current } = &self.drag {
            let rect = Rect::from_two_pos(*start, *current);
            outer.rect_filled(rect, 4, palette.accent_soft);
            outer.rect_stroke(rect, 4, Stroke::new(1.0, palette.accent), StrokeKind::Inside);
        }
        if self.canvas.nodes.is_empty() {
            outer.text(
                area.center(),
                Align2::CENTER_CENTER,
                t("canvas.view.empty_hint"),
                theme::medium(14.0),
                palette.text_tertiary,
            );
        }
        self.toolbar(ui, area, host);
        self.zoom_controls(ui, area);
        if let Some(err) = &self.error {
            outer.text(
                area.left_bottom() + vec2(12.0, -16.0),
                Align2::LEFT_CENTER,
                err,
                theme::medium(12.0),
                palette.red,
            );
        }
        self.picker_ui(ui, host);
        self.autosave(host);
        if self.dirty {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn save(&mut self, host: &mut dyn Host) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        host.write(&self.path, self.canvas.serialize().as_bytes())
            .map_err(|e| tf("canvas.view.save_failed", &[("error", &e)]))?;
        self.dirty = false;
        self.error = None;
        self.loaded_modified = host.modified(&self.path);
        Ok(())
    }

    fn file_changed(&mut self, host: &mut dyn Host) {
        if self.dirty {
            return;
        }
        let modified = host.modified(&self.path);
        if modified.is_some() && modified == self.loaded_modified {
            return;
        }
        self.reload(host);
        self.images.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_stack() {
        let mut history = History::new();
        let mut canvas = Canvas::default();
        history.record(&canvas);
        canvas.nodes.push(Node::new_text(
            "a",
            "um",
            Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0)),
        ));
        history.record(&canvas);
        canvas.nodes[0].set_text("dois");
        assert!(history.undo(&mut canvas));
        assert_eq!(canvas.nodes[0].text(), "um");
        assert!(history.undo(&mut canvas));
        assert!(canvas.nodes.is_empty());
        assert!(!history.undo(&mut canvas));
        assert!(history.redo(&mut canvas));
        assert_eq!(canvas.nodes.len(), 1);
        assert!(history.redo(&mut canvas));
        assert_eq!(canvas.nodes[0].text(), "dois");
        assert!(!history.redo(&mut canvas));
        history.record(&canvas);
        history.record(&canvas);
        assert_eq!(history.undo.len(), 3);
    }

    #[test]
    fn helpers() {
        assert_eq!(first_line("\n# Título\ntexto"), "Título");
        assert_eq!(section("# A\nx\n## B\ny\n# C\nz", "#B"), "## B\ny");
        assert_eq!(file_name("pasta/Nota.md"), "Nota");
        assert!(fuzzy("Projetos/Arquitetura.md", "arq").is_some());
        assert!(fuzzy("abc", "xyz").is_none());
    }
}
