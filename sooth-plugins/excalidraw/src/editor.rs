use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use serde_json::Value;
use sooth_api::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Event, Frame, Id, Key, Layout, Margin, Modifiers, Painter,
    Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, pos2, vec2,
};
use sooth_api::{FileView, Host, icons, theme, widgets};

use crate::config::Config;
use crate::document::{Document, Format};
use crate::i18n::{t, tf};
use crate::images::{ImageStore, Resolver};
use crate::render::{self, Camera, Context as RenderContext};
use crate::scene::{Element, Random, Style, new_element, rotate};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);
const HANDLE_SIZE: f32 = 8.0;
const BOUND_PADDING: f64 = 5.0;
const UNDO_LIMIT: usize = 80;
pub const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Hand,
    Selection,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Freedraw,
    Text,
    Image,
    Eraser,
}

impl Tool {
    fn element_kind(self) -> Option<&'static str> {
        match self {
            Tool::Rectangle => Some("rectangle"),
            Tool::Diamond => Some("diamond"),
            Tool::Ellipse => Some("ellipse"),
            Tool::Arrow => Some("arrow"),
            Tool::Line => Some("line"),
            Tool::Freedraw => Some("freedraw"),
            Tool::Text => Some("text"),
            _ => None,
        }
    }
}

fn tools() -> [(Tool, &'static str, &'static str, &'static str); 11] {
    [
        (Tool::Hand, icons::HAND, t("excalidraw.editor.tool_hand"), "H"),
        (
            Tool::Selection,
            icons::CURSOR,
            t("excalidraw.editor.tool_selection"),
            t("excalidraw.editor.shortcut_selection"),
        ),
        (
            Tool::Rectangle,
            icons::RECTANGLE,
            t("excalidraw.editor.tool_rectangle"),
            t("excalidraw.editor.shortcut_rectangle"),
        ),
        (
            Tool::Diamond,
            icons::DIAMOND,
            t("excalidraw.editor.tool_diamond"),
            t("excalidraw.editor.shortcut_diamond"),
        ),
        (
            Tool::Ellipse,
            icons::CIRCLE,
            t("excalidraw.editor.tool_ellipse"),
            t("excalidraw.editor.shortcut_ellipse"),
        ),
        (
            Tool::Arrow,
            icons::ARROW_UP_RIGHT,
            t("excalidraw.editor.tool_arrow"),
            t("excalidraw.editor.shortcut_arrow"),
        ),
        (
            Tool::Line,
            icons::LINE_SEGMENT,
            t("excalidraw.editor.tool_line"),
            t("excalidraw.editor.shortcut_line"),
        ),
        (
            Tool::Freedraw,
            icons::SCRIBBLE,
            t("excalidraw.editor.tool_freedraw"),
            t("excalidraw.editor.shortcut_freedraw"),
        ),
        (
            Tool::Text,
            icons::TEXT_T,
            t("excalidraw.editor.tool_text"),
            t("excalidraw.editor.shortcut_text"),
        ),
        (Tool::Image, icons::IMAGE, t("excalidraw.editor.tool_image"), "9"),
        (
            Tool::Eraser,
            icons::ERASER,
            t("excalidraw.editor.tool_eraser"),
            t("excalidraw.editor.shortcut_eraser"),
        ),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

impl Handle {
    const ALL: [Handle; 8] = [
        Handle::NorthWest,
        Handle::North,
        Handle::NorthEast,
        Handle::East,
        Handle::SouthEast,
        Handle::South,
        Handle::SouthWest,
        Handle::West,
    ];

    fn position(self, rect: Rect) -> Pos2 {
        match self {
            Handle::North => rect.center_top(),
            Handle::South => rect.center_bottom(),
            Handle::East => rect.right_center(),
            Handle::West => rect.left_center(),
            Handle::NorthEast => rect.right_top(),
            Handle::NorthWest => rect.left_top(),
            Handle::SouthEast => rect.right_bottom(),
            Handle::SouthWest => rect.left_bottom(),
        }
    }

    fn moves(self) -> (i8, i8) {
        match self {
            Handle::North => (0, -1),
            Handle::South => (0, 1),
            Handle::East => (1, 0),
            Handle::West => (-1, 0),
            Handle::NorthEast => (1, -1),
            Handle::NorthWest => (-1, -1),
            Handle::SouthEast => (1, 1),
            Handle::SouthWest => (-1, 1),
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Handle::North | Handle::South => CursorIcon::ResizeVertical,
            Handle::East | Handle::West => CursorIcon::ResizeHorizontal,
            Handle::NorthEast | Handle::SouthWest => CursorIcon::ResizeNeSw,
            Handle::NorthWest | Handle::SouthEast => CursorIcon::ResizeNwSe,
        }
    }
}

#[derive(Clone)]
struct Attach {
    element: String,
    u: f64,
    v: f64,
}

#[derive(Clone)]
struct Link {
    id: String,
    x: f64,
    y: f64,
    points: Vec<[f64; 2]>,
    start: Option<Attach>,
    end: Option<Attach>,
}

enum Drag {
    None,
    Pan,
    Create {
        id: String,
        start: (f64, f64),
    },
    Move {
        start: (f64, f64),
        originals: Vec<(String, f64, f64)>,
        links: Vec<Link>,
        bounds: Option<crate::snap::Bounds>,
        ids: HashSet<String>,
    },
    Resize {
        handle: Handle,
        bounds: (f64, f64, f64, f64),
        originals: Vec<Element>,
        links: Vec<Link>,
    },
    Point {
        id: String,
        index: usize,
    },
    BoxSelect {
        start: Pos2,
        current: Pos2,
    },
    Erase,
}

struct TextEditing {
    id: String,
    text: String,
    focus_requested: bool,
    original: Option<String>,
}

enum LoadState {
    Loading(Receiver<Result<Document, String>>),
    Ready,
    Failed(String),
}

struct ImagePicker {
    query: String,
    files: Vec<PathBuf>,
}

pub struct Editor {
    path: PathBuf,
    config: Config,
    load: LoadState,
    document: Document,
    camera: Camera,
    needs_fit: bool,
    tool: Tool,
    selection: Vec<String>,
    drag: Drag,
    drag_changed: bool,
    undo: Vec<Vec<Element>>,
    redo: Vec<Vec<Element>>,
    dirty: bool,
    last_change: Instant,
    images: ImageStore,
    style: Style,
    editing: Option<TextEditing>,
    clipboard: Vec<Element>,
    picker: Option<ImagePicker>,
    random: Random,
    loaded_modified: Option<SystemTime>,
    viewport: Rect,
    error: Option<String>,
    pending_layout: Vec<String>,
    pending_wrap: Vec<String>,
    proposal: Option<crate::review::ProposalView>,
    proposal_hidden: bool,
    guides: Vec<crate::snap::Guide>,
    image_drop: Option<Pos2>,
    toolbar_pinned: bool,
}

const ARROW_LABEL_WIDTH: f64 = 220.0;

fn layer_key(element: &Element) -> String {
    match (element.group_ids.last(), element.container()) {
        (Some(group), _) => format!("group:{group}"),
        (None, Some(container)) => format!("element:{container}"),
        (None, None) => format!("element:{}", element.id),
    }
}

fn layer_units(elements: Vec<Element>) -> Vec<Vec<Element>> {
    let keys: Vec<String> = elements.iter().map(layer_key).collect();
    let mut order: Vec<String> = Vec::new();
    let mut units: std::collections::HashMap<String, Vec<Element>> = std::collections::HashMap::new();
    for (element, key) in elements.into_iter().zip(keys) {
        if !units.contains_key(&key) {
            order.push(key.clone());
        }
        units.entry(key).or_default().push(element);
    }
    order.into_iter().filter_map(|key| units.remove(&key)).collect()
}

fn step_order(picked: &[bool], to_front: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..picked.len()).collect();
    if to_front {
        for i in (0..order.len().saturating_sub(1)).rev() {
            if picked[order[i]] && !picked[order[i + 1]] {
                order.swap(i, i + 1);
            }
        }
    } else {
        for i in 1..order.len() {
            if picked[order[i]] && !picked[order[i - 1]] {
                order.swap(i, i - 1);
            }
        }
    }
    order
}

enum MenuAction {
    Order(bool, bool),
    Duplicate,
    Lock(bool),
    Delete,
}

pub fn spawn_load(absolute: PathBuf, format: Format) -> Receiver<Result<Document, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = std::fs::read_to_string(&absolute)
            .map_err(|e| tf("excalidraw.editor.read_file_failed", &[("error", &e)]))
            .and_then(|content| Document::parse(&content, format));
        let _ = tx.send(result);
    });
    rx
}

fn distance_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()
}

fn point_in_polygon(p: (f64, f64), polygon: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let n = polygon.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn near_polyline(p: (f64, f64), points: &[(f64, f64)], closed: bool, tolerance: f64) -> bool {
    if points.len() == 1 {
        return distance_to_segment(p, points[0], points[0]) <= tolerance;
    }
    let count = if closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    (0..count).any(|i| distance_to_segment(p, points[i], points[(i + 1) % points.len()]) <= tolerance)
}

fn hit_element(element: &Element, x: f64, y: f64, tolerance: f64) -> bool {
    let (cx, cy) = element.center();
    let (lx, ly) = if element.angle != 0.0 {
        rotate(x, y, cx, cy, -element.angle)
    } else {
        (x, y)
    };
    let p = (lx, ly);
    let (x1, y1, x2, y2) = element.local_bounds();
    let tolerance = tolerance + element.stroke_width / 2.0;
    if lx < x1 - tolerance || lx > x2 + tolerance || ly < y1 - tolerance || ly > y2 + tolerance {
        return false;
    }
    match element.kind.as_str() {
        "text" | "image" | "embeddable" | "iframe" => true,
        "rectangle" | "diamond" | "ellipse" => {
            let polygon = render::outline(element);
            let filled = render::parse_color(&element.background_color).a() > 0;
            (filled && point_in_polygon(p, &polygon)) || near_polyline(p, &polygon, true, tolerance)
        }
        "frame" | "magicframe" => {
            let polygon = render::outline(element);
            near_polyline(p, &polygon, true, tolerance) || (ly < y1 && ly > y1 - 24.0 && lx < x1 + 160.0)
        }
        "line" | "arrow" => {
            let path = render::linear_path(element);
            let filled = render::parse_color(&element.background_color).a() > 0;
            (filled && path.len() > 2 && point_in_polygon(p, &path)) || near_polyline(p, &path, false, tolerance)
        }
        "freedraw" => {
            let points = element.points.as_deref().unwrap_or(&[]);
            let step = (points.len() / 1500).max(1);
            let path: Vec<(f64, f64)> = points
                .iter()
                .step_by(step)
                .map(|q| (element.x + q[0], element.y + q[1]))
                .collect();
            near_polyline(p, &path, false, tolerance + element.stroke_width)
        }
        _ => true,
    }
}

fn wrap_text(painter: &Painter, text: &str, font_size: f64, family: Option<i64>, max_width: f64) -> String {
    let font = render::font_for(family, font_size as f32);
    let measure = |s: &str| {
        painter
            .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x as f64
    };
    let mut out: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if measure(&candidate) <= max_width || line.is_empty() {
                line = candidate;
            } else {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        out.push(line);
    }
    out.join("\n")
}

const SNAP_DISTANCE: f32 = 6.0;
const LINK_TOUCH: f32 = 10.0;
const ANCHOR_SNAP: f32 = 14.0;
const ANCHOR_REACH: f32 = 56.0;

fn bindable(element: &Element) -> bool {
    !element.is_deleted
        && element.container().is_none()
        && matches!(
            element.kind.as_str(),
            "rectangle" | "diamond" | "ellipse" | "image" | "frame" | "text"
        )
}

fn anchors_of(element: &Element) -> [(f64, f64); 4] {
    let (x1, y1, x2, y2) = element.local_bounds();
    let (cx, cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
    [(cx, y1), (x2, cy), (cx, y2), (x1, cy)].map(|(x, y)| rotate(x, y, cx, cy, element.angle))
}

fn pasted_image_name(now: chrono::DateTime<chrono::Local>) -> String {
    format!("Pasted Image {}.png", now.format("%Y%m%d%H%M%S_%3f"))
}

fn image_paths_in(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let raw = line.strip_prefix("file://").unwrap_or(line);
            let path = PathBuf::from(percent_decode(raw));
            let is_image = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
                )
            });
            (path.is_absolute() && is_image && path.is_file()).then_some(path)
        })
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn random_file_id(random: &mut Random) -> String {
    (0..5).map(|_| format!("{:08x}", random.next_u64() as u32)).collect()
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        _ => "image/png",
    }
}

fn swatch(ui: &mut Ui, color: &str, selected: bool) -> Response {
    let palette = theme::Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let inner = rect.shrink(2.0);
    let parsed = render::parse_color(color);
    if parsed.a() == 0 {
        ui.painter().rect_filled(inner, 5, palette.surface);
        ui.painter()
            .line_segment([inner.left_bottom(), inner.right_top()], Stroke::new(1.5, palette.red));
    } else {
        ui.painter().rect_filled(inner, 5, parsed);
    }
    ui.painter()
        .rect_stroke(inner, 5, Stroke::new(1.0, palette.separator), StrokeKind::Inside);
    if selected {
        ui.painter()
            .rect_stroke(rect, 6, Stroke::new(1.5, palette.accent), StrokeKind::Inside);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(color)
}

#[derive(Clone, Copy)]
enum Glyph<'a> {
    Fill(&'a str),
    Width(f64),
    Style(&'a str),
    Rough(f64),
    Corner(bool),
    Head(Option<&'a str>, bool),
    ArrowType(&'a str),
    Font(i64),
}

fn draw_glyph(painter: &Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let c = rect.center();
    let left = rect.left() + 8.0;
    let right = rect.right() - 8.0;
    let thin = Stroke::new(1.6, color);
    match glyph {
        Glyph::Width(width) => {
            let height = (width as f32 * 1.1).max(1.3);
            painter.rect_filled(
                Rect::from_min_max(pos2(left, c.y - height / 2.0), pos2(right, c.y + height / 2.0)),
                height / 2.0,
                color,
            );
        }
        Glyph::Style(style) => match style {
            "dashed" => {
                let segment = (right - left - 6.0) / 3.0;
                for i in 0..3 {
                    let x = left + i as f32 * (segment + 3.0);
                    painter.line_segment([pos2(x, c.y), pos2(x + segment, c.y)], Stroke::new(2.0, color));
                }
            }
            "dotted" => {
                let mut x = left + 1.0;
                while x <= right {
                    painter.circle_filled(pos2(x, c.y), 1.2, color);
                    x += 3.6;
                }
            }
            _ => {
                painter.line_segment([pos2(left, c.y), pos2(right, c.y)], Stroke::new(2.0, color));
            }
        },
        Glyph::Rough(level) => {
            let wave = |offset: f32, amplitude: f32| -> Vec<Pos2> {
                (0..=16)
                    .map(|i| {
                        let t = i as f32 / 16.0;
                        let x = left + t * (right - left);
                        let y = c.y + offset + (t * std::f32::consts::TAU * 1.2).sin() * amplitude;
                        pos2(x, y)
                    })
                    .collect()
            };
            painter.add(egui::epaint::PathShape::line(wave(0.0, 3.0), thin));
            if level >= 1.0 {
                painter.add(egui::epaint::PathShape::line(wave(1.6, 3.4), Stroke::new(1.2, color)));
            }
            if level >= 2.0 {
                painter.add(egui::epaint::PathShape::line(wave(-1.4, 2.4), Stroke::new(1.4, color)));
                painter.add(egui::epaint::PathShape::line(wave(2.8, 2.0), Stroke::new(1.0, color)));
            }
        }
        Glyph::Corner(sharp) => {
            let top = rect.top() + 9.0;
            let bottom = rect.bottom() - 8.0;
            let x = rect.left() + 9.0;
            let end = rect.right() - 8.0;
            if sharp {
                painter.add(egui::epaint::PathShape::line(
                    vec![pos2(x, bottom), pos2(x, top), pos2(end, top)],
                    Stroke::new(2.0, color),
                ));
            } else {
                let radius = 8.0;
                let mut points = vec![pos2(x, bottom), pos2(x, top + radius)];
                for i in 0..=8 {
                    let angle = std::f32::consts::PI + i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
                    points.push(pos2(
                        x + radius + angle.cos() * radius,
                        top + radius + angle.sin() * radius,
                    ));
                }
                points.push(pos2(end, top));
                painter.add(egui::epaint::PathShape::line(points, Stroke::new(2.0, color)));
            }
        }
        Glyph::Fill(kind) => {
            let square = Rect::from_center_size(c, vec2(15.0, 15.0));
            match kind {
                "solid" => {
                    painter.rect_filled(square, 3, color);
                }
                _ => {
                    let clipped = painter.with_clip_rect(square);
                    let step = if kind == "cross-hatch" { 4.0 } else { 3.5 };
                    let mut offset = -square.width();
                    while offset < square.width() {
                        let a = pos2(square.left() + offset, square.bottom());
                        let b = pos2(square.left() + offset + square.height(), square.top());
                        clipped.line_segment([a, b], Stroke::new(1.0, color));
                        if kind == "cross-hatch" {
                            let a = pos2(square.left() + offset, square.top());
                            let b = pos2(square.left() + offset + square.height(), square.bottom());
                            clipped.line_segment([a, b], Stroke::new(1.0, color));
                        }
                        offset += step;
                    }
                    painter.rect_stroke(square, 3, Stroke::new(1.4, color), StrokeKind::Inside);
                }
            }
        }
        Glyph::Head(kind, at_start) => {
            let (tip, tail) = if at_start { (left, right) } else { (right, left) };
            let direction = if at_start { -1.0 } else { 1.0 };
            let stroke = Stroke::new(1.8, color);
            let shaft_end = match kind {
                Some("triangle") | Some("dot") => tip - direction * 5.0,
                _ => tip,
            };
            painter.line_segment([pos2(tail, c.y), pos2(shaft_end, c.y)], stroke);
            match kind {
                Some("arrow") => {
                    painter.line_segment([pos2(tip, c.y), pos2(tip - direction * 6.0, c.y - 5.0)], stroke);
                    painter.line_segment([pos2(tip, c.y), pos2(tip - direction * 6.0, c.y + 5.0)], stroke);
                }
                Some("triangle") => {
                    painter.add(egui::epaint::PathShape::convex_polygon(
                        vec![
                            pos2(tip, c.y),
                            pos2(tip - direction * 8.0, c.y - 5.0),
                            pos2(tip - direction * 8.0, c.y + 5.0),
                        ],
                        color,
                        Stroke::NONE,
                    ));
                }
                Some("bar") => {
                    painter.line_segment([pos2(tip, c.y - 6.0), pos2(tip, c.y + 6.0)], stroke);
                }
                Some("dot") => {
                    painter.circle_filled(pos2(tip - direction * 3.0, c.y), 3.6, color);
                }
                _ => {}
            }
        }
        Glyph::ArrowType(kind) => {
            let stroke = Stroke::new(1.8, color);
            let start = pos2(rect.left() + 9.0, rect.bottom() - 9.0);
            let end = pos2(rect.right() - 9.0, rect.top() + 9.0);
            let (path, last_direction): (Vec<Pos2>, Vec2) = match kind {
                "round" => {
                    let control = pos2(start.x + 2.0, end.y + 1.0);
                    let points: Vec<Pos2> = (0..=12)
                        .map(|i| {
                            let t = i as f32 / 12.0;
                            let a = start.lerp(control, t);
                            let b = control.lerp(end, t);
                            a.lerp(b, t)
                        })
                        .collect();
                    (points, vec2(1.0, 0.0))
                }
                "elbow" => {
                    let mid = (start.x + end.x) / 2.0;
                    (vec![start, pos2(mid, start.y), pos2(mid, end.y), end], vec2(1.0, 0.0))
                }
                _ => (vec![start, end], (end - start).normalized()),
            };
            painter.add(egui::epaint::PathShape::line(path, stroke));
            let back = -last_direction * 5.5;
            let side = last_direction.rot90() * 4.0;
            painter.line_segment([end, end + back + side], stroke);
            painter.line_segment([end, end + back - side], stroke);
        }
        Glyph::Font(family) => {
            painter.text(
                c,
                Align2::CENTER_CENTER,
                "Aa",
                render::font_for(Some(family), 16.0),
                color,
            );
        }
    }
}

fn icon_choice(ui: &mut Ui, glyph: Glyph, selected: bool, tooltip: &str) -> bool {
    let palette = theme::Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 30.0), Sense::click());
    let fill = if selected {
        palette.accent_soft
    } else if response.hovered() {
        palette.fill_strong
    } else {
        palette.fill
    };
    ui.painter().rect_filled(rect, 7, fill);
    let color = if selected { palette.accent } else { palette.text };
    draw_glyph(ui.painter(), rect, glyph, color);
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

fn choice_button(ui: &mut Ui, label: &str, selected: bool, tooltip: &str) -> bool {
    let palette = theme::Palette::of(ui.ctx());
    let font = if label.chars().count() <= 2 {
        theme::regular(15.0)
    } else {
        theme::medium(11.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, palette.text);
    let size = vec2((galley.size().x + 14.0).max(30.0), 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if selected {
        palette.accent_soft
    } else if response.hovered() {
        palette.fill_strong
    } else {
        palette.fill
    };
    ui.painter().rect_filled(rect, 7, fill);
    let color = if selected { palette.accent } else { palette.text };
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let response = if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    };
    response.clicked()
}

impl Editor {
    pub fn open(path: &Path, config: Config, host: &mut dyn Host) -> Self {
        let format = Format::for_path(path);
        let absolute = host.vault_root().join(path);
        let toolbar_pinned = crate::config::toolbar_pinned(host);
        Self {
            toolbar_pinned,
            path: path.to_path_buf(),
            config,
            load: LoadState::Loading(spawn_load(absolute, format)),
            document: Document::empty(format),
            camera: Camera {
                origin: Pos2::ZERO,
                zoom: 1.0,
            },
            needs_fit: true,
            tool: Tool::Selection,
            selection: Vec::new(),
            drag: Drag::None,
            drag_changed: false,
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            last_change: Instant::now(),
            images: ImageStore::default(),
            style: Style::default(),
            editing: None,
            clipboard: Vec::new(),
            picker: None,
            random: Random::new(),
            loaded_modified: host.modified(path),
            viewport: Rect::NOTHING,
            error: None,
            pending_layout: Vec::new(),
            pending_wrap: Vec::new(),
            proposal: None,
            proposal_hidden: false,
            guides: Vec::new(),
            image_drop: None,
        }
    }

    fn poll_load(&mut self) {
        let LoadState::Loading(rx) = &self.load else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(document)) => {
                self.style = Style::from_app_state(&document.scene.app_state);
                self.document = document;
                self.load = LoadState::Ready;
                self.needs_fit = true;
                self.images.clear();
                self.selection.retain(|id| self.document.scene.find(id).is_some());
            }
            Ok(Err(err)) => self.load = LoadState::Failed(err),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.load = LoadState::Failed(t("excalidraw.editor.load_failed").into());
            }
        }
    }

    fn reload(&mut self, host: &dyn Host) {
        let absolute = host.vault_root().join(&self.path);
        self.load = LoadState::Loading(spawn_load(absolute, Format::for_path(&self.path)));
        self.loaded_modified = host.modified(&self.path);
    }

    fn snapshot(&mut self) {
        self.undo.push(self.document.scene.elements.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.last_change = Instant::now();
    }

    fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            let current = std::mem::replace(&mut self.document.scene.elements, previous);
            self.redo.push(current);
            self.selection.retain(|id| self.document.scene.find(id).is_some());
            self.changed();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            let current = std::mem::replace(&mut self.document.scene.elements, next);
            self.undo.push(current);
            self.selection.retain(|id| self.document.scene.find(id).is_some());
            self.changed();
        }
    }

    fn effective_dark(&self, host: &dyn Host) -> bool {
        self.document.scene.is_dark() || (self.config.dark_canvas && host.is_dark())
    }

    fn element_at(&self, x: f64, y: f64) -> Option<String> {
        let tolerance = 6.0 / self.camera.zoom as f64;
        let elements = &self.document.scene.elements;
        for element in elements.iter().rev() {
            if element.is_deleted || element.locked {
                continue;
            }
            if hit_element(element, x, y, tolerance) {
                if let Some(container) = element.container()
                    && elements.iter().any(|e| e.id == container && !e.is_deleted)
                {
                    return Some(container.to_string());
                }
                return Some(element.id.clone());
            }
        }
        None
    }

    fn container_at(&self, x: f64, y: f64) -> Option<String> {
        self.document
            .scene
            .elements
            .iter()
            .rev()
            .filter(|e| !e.is_deleted && !e.locked && matches!(e.kind.as_str(), "rectangle" | "diamond" | "ellipse"))
            .find(|e| hit_element_area(e, x, y, 0.0))
            .map(|e| e.id.clone())
    }

    fn expand_groups(&self, id: &str) -> Vec<String> {
        let scene = &self.document.scene;
        let Some(element) = scene.find(id) else {
            return Vec::new();
        };
        match element.group_ids.last() {
            Some(group) => scene
                .elements
                .iter()
                .filter(|e| !e.is_deleted && e.group_ids.contains(group))
                .map(|e| e.id.clone())
                .collect(),
            None => vec![id.to_string()],
        }
    }

    fn select(&mut self, id: &str, additive: bool) {
        let ids = self.expand_groups(id);
        if additive {
            if self.selection.contains(&id.to_string()) {
                self.selection.retain(|s| !ids.contains(s));
            } else {
                for id in ids {
                    if !self.selection.contains(&id) {
                        self.selection.push(id);
                    }
                }
            }
        } else {
            self.selection = ids;
        }
    }

    fn selected_elements(&self) -> Vec<&Element> {
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| !e.is_deleted && self.selection.contains(&e.id))
            .collect()
    }

    fn selection_bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let mut bounds: Option<(f64, f64, f64, f64)> = None;
        for element in self.selected_elements() {
            let b = element.rotated_bounds();
            bounds = Some(match bounds {
                None => b,
                Some(a) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
            });
        }
        bounds
    }

    fn selection_screen_rect(&self) -> Option<Rect> {
        let (x1, y1, x2, y2) = self.selection_bounds()?;
        Some(Rect::from_two_pos(self.camera.to_screen(x1, y1), self.camera.to_screen(x2, y2)).expand(4.0))
    }

    fn single_linear(&self) -> Option<&Element> {
        let selected = self.selected_elements();
        (selected.len() == 1 && selected[0].is_linear()).then(|| selected[0])
    }

    fn delete_ids(&mut self, ids: &[String]) {
        let scene = &mut self.document.scene;
        let mut doomed: HashSet<String> = ids.iter().cloned().collect();
        for element in &scene.elements {
            if doomed.contains(&element.id) {
                for text in element.bound_ids("text") {
                    doomed.insert(text);
                }
            }
        }
        scene.elements.retain(|e| !doomed.contains(&e.id));
        for element in scene.elements.iter_mut() {
            for id in &doomed {
                element.remove_bound(id);
            }
            if element.container().is_some_and(|c| doomed.contains(c)) {
                element.container_id = Some(None);
            }
            for binding in [&mut element.start_binding, &mut element.end_binding] {
                if crate::scene::Element::binding_target(binding).is_some_and(|t| doomed.contains(&t)) {
                    *binding = Some(Value::Null);
                }
            }
        }
        self.selection.retain(|id| !doomed.contains(id));
    }

    fn delete_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot();
        let ids = self.selection.clone();
        self.delete_ids(&ids);
        self.selection.clear();
        self.changed();
    }

    fn clone_elements(&mut self, source: &[Element], offset: f64) -> Vec<String> {
        let mut ids = std::collections::HashMap::new();
        let mut groups = std::collections::HashMap::new();
        for element in source {
            ids.insert(element.id.clone(), self.random.id());
        }
        let mut created = Vec::new();
        for element in source {
            let mut copy = element.clone();
            copy.id = ids[&element.id].clone();
            copy.x += offset;
            copy.y += offset;
            copy.seed = self.random.int();
            copy.version = 1;
            copy.version_nonce = self.random.int();
            copy.updated = crate::scene::now_millis();
            copy.index = None;
            copy.group_ids = copy
                .group_ids
                .iter()
                .map(|g| groups.entry(g.clone()).or_insert_with(|| self.random.id()).clone())
                .collect();
            if let Some(container) = copy.container().map(str::to_string) {
                copy.container_id = Some(ids.get(&container).cloned());
            }
            if let Some(list) = copy.bound_elements.as_mut() {
                list.retain_mut(|b| {
                    let Some(old) = b.get("id").and_then(Value::as_str).map(str::to_string) else {
                        return false;
                    };
                    match ids.get(&old) {
                        Some(new_id) => {
                            b["id"] = Value::from(new_id.clone());
                            true
                        }
                        None => false,
                    }
                });
            }
            for binding in [&mut copy.start_binding, &mut copy.end_binding] {
                if let Some(target) = crate::scene::Element::binding_target(binding) {
                    match ids.get(&target) {
                        Some(new_id) => {
                            if let Some(b) = binding.as_mut() {
                                b["elementId"] = Value::from(new_id.clone());
                            }
                        }
                        None => *binding = Some(Value::Null),
                    }
                }
            }
            created.push(copy.id.clone());
            self.document.scene.elements.push(copy);
        }
        created
    }

    fn duplicate(&mut self) {
        let source: Vec<Element> = self.collect_with_bound_text(&self.selection.clone());
        if source.is_empty() {
            return;
        }
        self.snapshot();
        let created = self.clone_elements(&source, 10.0);
        let created_set: HashSet<&String> = created.iter().collect();
        self.selection = self
            .document
            .scene
            .elements
            .iter()
            .filter(|e| created_set.contains(&e.id) && e.container().is_none())
            .map(|e| e.id.clone())
            .collect();
        self.changed();
    }

    fn collect_with_bound_text(&self, ids: &[String]) -> Vec<Element> {
        let mut wanted: HashSet<String> = ids.iter().cloned().collect();
        for element in &self.document.scene.elements {
            if wanted.contains(&element.id) {
                for text in element.bound_ids("text") {
                    wanted.insert(text);
                }
            }
        }
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| !e.is_deleted && wanted.contains(&e.id))
            .cloned()
            .collect()
    }

    fn copy(&mut self, ctx: &egui::Context) {
        let elements = self.collect_with_bound_text(&self.selection.clone());
        if elements.is_empty() {
            return;
        }
        let mut files = serde_json::Map::new();
        for element in &elements {
            if let Some(id) = element.file()
                && let Some(file) = self.document.scene.files.get(id)
            {
                files.insert(id.to_string(), file.clone());
            }
        }
        let payload = serde_json::json!({
            "type": "excalidraw/clipboard",
            "elements": elements,
            "files": files,
        });
        ctx.copy_text(payload.to_string());
        self.clipboard = elements;
    }

    fn paste(&mut self, text: Option<&str>, painter: &Painter) {
        let parsed: Option<(Vec<Element>, serde_json::Map<String, Value>)> = text.and_then(|t| {
            let value: Value = serde_json::from_str(t).ok()?;
            if value.get("type").and_then(Value::as_str) != Some("excalidraw/clipboard") {
                return None;
            }
            let elements = serde_json::from_value(value.get("elements")?.clone()).ok()?;
            let files = value
                .get("files")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            Some((elements, files))
        });
        let (elements, files) = match parsed {
            Some(parsed) => parsed,
            None => match text.filter(|t| !t.trim().is_empty() && !t.trim_start().starts_with('{')) {
                Some(text) => {
                    self.snapshot();
                    let center = self.camera.to_scene(self.viewport.center());
                    let mut element = new_element("text", center.0, center.1, &self.style, &mut self.random);
                    let (w, h) =
                        render::measure_text(painter, text, self.style.font_size, Some(self.style.font_family), 1.25);
                    element.text = Some(text.to_string());
                    element.original_text = Some(text.to_string());
                    element.width = w;
                    element.height = h;
                    element.x -= w / 2.0;
                    element.y -= h / 2.0;
                    self.selection = vec![element.id.clone()];
                    self.document.scene.elements.push(element);
                    self.changed();
                    return;
                }
                None => (self.clipboard.clone(), serde_json::Map::new()),
            },
        };
        if elements.is_empty() {
            return;
        }
        self.snapshot();
        for (id, file) in files {
            self.document.scene.files.entry(id).or_insert(file);
        }
        let bounds = elements.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, e| {
            let b = e.rotated_bounds();
            (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
        });
        let pointer = painter
            .ctx()
            .input(|i| i.pointer.hover_pos())
            .filter(|p| self.viewport.contains(*p))
            .unwrap_or(self.viewport.center());
        let target = self.camera.to_scene(pointer);
        let offset_x = target.0 - (bounds.0 + bounds.2) / 2.0;
        let offset_y = target.1 - (bounds.1 + bounds.3) / 2.0;
        let mut shifted = elements;
        for element in shifted.iter_mut() {
            element.x += offset_x;
            element.y += offset_y;
        }
        let created = self.clone_elements(&shifted, 0.0);
        let created_set: HashSet<&String> = created.iter().collect();
        self.selection = self
            .document
            .scene
            .elements
            .iter()
            .filter(|e| created_set.contains(&e.id) && e.container().is_none())
            .map(|e| e.id.clone())
            .collect();
        self.changed();
    }

    fn reorder(&mut self, to_front: bool, single_step: bool) {
        if self.selection.is_empty() {
            return;
        }
        self.snapshot();
        let selected: HashSet<String> = self
            .collect_with_bound_text(&self.selection.clone())
            .into_iter()
            .map(|e| e.id)
            .collect();
        if single_step {
            let elements = std::mem::take(&mut self.document.scene.elements);
            let mut units = layer_units(elements);
            let picked: Vec<bool> = units
                .iter()
                .map(|unit| unit.iter().any(|e| selected.contains(&e.id)))
                .collect();
            let order = step_order(&picked, to_front);
            let mut moved = vec![false; units.len()];
            for (position, original) in order.iter().enumerate() {
                moved[*original] = position != *original;
            }
            let mut slots: Vec<Option<Vec<Element>>> = units.drain(..).map(Some).collect();
            let mut result = Vec::new();
            for original in order {
                let mut unit = slots[original].take().unwrap_or_default();
                if moved[original] {
                    for element in unit.iter_mut() {
                        element.index = None;
                    }
                }
                result.extend(unit);
            }
            self.document.scene.elements = result;
        } else {
            let elements = std::mem::take(&mut self.document.scene.elements);
            let (mut moving, rest): (Vec<Element>, Vec<Element>) =
                elements.into_iter().partition(|e| selected.contains(&e.id));
            for element in moving.iter_mut() {
                element.index = None;
            }
            self.document.scene.elements = if to_front {
                let mut rest = rest;
                rest.extend(moving);
                rest
            } else {
                moving.extend(rest);
                moving
            };
        }
        for element in self.document.scene.elements.iter_mut() {
            if selected.contains(&element.id) {
                element.touch(&mut self.random);
            }
        }
        self.changed();
    }

    fn apply<F: Fn(&mut Element)>(&mut self, include_bound_text: bool, change: F) {
        let ids: HashSet<String> = if include_bound_text {
            self.collect_with_bound_text(&self.selection.clone())
                .into_iter()
                .map(|e| e.id)
                .collect()
        } else {
            self.selection.iter().cloned().collect()
        };
        if ids.is_empty() {
            return;
        }
        self.snapshot();
        for element in self.document.scene.elements.iter_mut() {
            if ids.contains(&element.id) {
                change(element);
                element.touch(&mut self.random);
            }
        }
        self.changed();
    }

    fn layout_bound_text(&mut self, container_id: &str, painter: &Painter) {
        let scene = &mut self.document.scene;
        let Some(container) = scene.find(container_id).cloned() else {
            return;
        };
        let Some(text_id) = container.bound_text_id() else {
            return;
        };
        let Some(text) = scene.find(text_id.as_str()).cloned() else {
            return;
        };
        let font_size = text.font_size.unwrap_or(20.0);
        let line_height = text.line_height.unwrap_or(1.25);
        if let Some((cx, cy)) = container.label_anchor() {
            let original = text.original_text.clone().or(text.text.clone()).unwrap_or_default();
            let wrapped = wrap_text(painter, &original, font_size, text.font_family, ARROW_LABEL_WIDTH);
            let (width, height) = render::measure_text(painter, &wrapped, font_size, text.font_family, line_height);
            if let Some(t) = scene.find_mut(&text_id) {
                t.text = Some(wrapped);
                t.width = width;
                t.height = height;
                t.angle = 0.0;
                t.x = cx - width / 2.0;
                t.y = cy - height / 2.0;
            }
            return;
        }
        let factor = match container.kind.as_str() {
            "ellipse" => std::f64::consts::FRAC_1_SQRT_2,
            "diamond" => 0.5,
            _ => 1.0,
        };
        let max_width = (container.width.abs() * factor - BOUND_PADDING * 2.0).max(font_size);
        let original = text.original_text.clone().or(text.text.clone()).unwrap_or_default();
        let wrapped = wrap_text(painter, &original, font_size, text.font_family, max_width);
        let (width, height) = render::measure_text(painter, &wrapped, font_size, text.font_family, line_height);
        let needed = height / factor + BOUND_PADDING * 2.0;
        if container.height.abs() < needed
            && let Some(c) = scene.find_mut(container_id)
        {
            c.height = needed;
        }
        let container = scene.find(container_id).cloned().unwrap_or(container);
        let (cx, cy) = (
            container.x + container.width / 2.0,
            container.y + container.height / 2.0,
        );
        if let Some(t) = scene.find_mut(&text_id) {
            t.text = Some(wrapped);
            t.width = width;
            t.height = height;
            t.angle = container.angle;
            t.x = match t.text_align.as_deref() {
                Some("left") => container.x + (container.width - container.width * factor) / 2.0 + BOUND_PADDING,
                Some("right") => {
                    container.x + container.width
                        - (container.width - container.width * factor) / 2.0
                        - BOUND_PADDING
                        - width
                }
                _ => cx - width / 2.0,
            };
            t.y = match t.vertical_align.as_deref() {
                Some("top") => container.y + (container.height - container.height * factor) / 2.0 + BOUND_PADDING,
                Some("bottom") => {
                    container.y + container.height
                        - (container.height - container.height * factor) / 2.0
                        - BOUND_PADDING
                        - height
                }
                _ => cy - height / 2.0,
            };
        }
    }

    fn place_arrow_labels(&mut self) {
        let scene = &mut self.document.scene;
        let labels: Vec<(String, (f64, f64))> = scene
            .elements
            .iter()
            .filter(|e| !e.is_deleted && e.is_linear())
            .filter_map(|arrow| Some((arrow.bound_text_id()?, arrow.label_anchor()?)))
            .collect();
        for (text_id, (cx, cy)) in labels {
            if let Some(text) = scene.find_mut(&text_id) {
                let (x, y) = (cx - text.width / 2.0, cy - text.height / 2.0);
                if (text.x - x).abs() > 0.01 || (text.y - y).abs() > 0.01 {
                    text.x = x;
                    text.y = y;
                }
            }
        }
    }

    fn start_text_edit(&mut self, id: &str) {
        let Some(element) = self.document.scene.find(id) else {
            return;
        };
        let text = element
            .original_text
            .clone()
            .or_else(|| element.text.clone())
            .unwrap_or_default();
        self.editing = Some(TextEditing {
            id: id.to_string(),
            original: Some(text.clone()),
            text,
            focus_requested: false,
        });
        self.selection = vec![element.container().unwrap_or(id).to_string()];
    }

    fn edit_container_text(&mut self, container_id: &str, painter: &Painter) {
        if let Some(existing) = self
            .document
            .scene
            .find(container_id)
            .and_then(|c| c.bound_text_id())
            .filter(|t| self.document.scene.find(t).is_some())
        {
            self.start_text_edit(&existing);
            return;
        }
        let Some(container) = self.document.scene.find(container_id).cloned() else {
            return;
        };
        self.snapshot();
        let mut style = self.style.clone();
        style.stroke_color = container.stroke_color.clone();
        let mut text = new_element("text", container.x, container.y, &style, &mut self.random);
        text.container_id = Some(Some(container_id.to_string()));
        text.text_align = Some("center".into());
        text.vertical_align = Some("middle".into());
        text.opacity = container.opacity;
        text.group_ids = container.group_ids.clone();
        text.frame_id = container.frame_id.clone();
        let text_id = text.id.clone();
        let position = self
            .document
            .scene
            .position(container_id)
            .map(|p| p + 1)
            .unwrap_or(self.document.scene.elements.len());
        self.document.scene.elements.insert(position, text);
        if let Some(c) = self.document.scene.find_mut(container_id) {
            c.add_bound(&text_id, "text");
        }
        self.layout_bound_text(container_id, painter);
        self.editing = Some(TextEditing {
            id: text_id,
            text: String::new(),
            focus_requested: false,
            original: None,
        });
        self.selection = vec![container_id.to_string()];
    }

    fn commit_text(&mut self, painter: &Painter) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let unchanged = editing.original.as_deref() == Some(editing.text.as_str());
        if unchanged {
            return;
        }
        if editing.original.is_some() {
            self.snapshot();
        }
        let trimmed_empty = editing.text.trim().is_empty();
        let Some(element) = self.document.scene.find(&editing.id).cloned() else {
            return;
        };
        if trimmed_empty {
            self.delete_ids(std::slice::from_ref(&editing.id));
            self.changed();
            return;
        }
        let container = element.container().map(str::to_string);
        if let Some(t) = self.document.scene.find_mut(&editing.id) {
            t.original_text = Some(editing.text.clone());
            t.text = Some(editing.text.clone());
            t.touch(&mut self.random);
        }
        match container {
            Some(container) => self.layout_bound_text(&container, painter),
            None => {
                let font_size = element.font_size.unwrap_or(20.0);
                let line_height = element.line_height.unwrap_or(1.25);
                if element.auto_resize == Some(false) && element.width > 0.0 {
                    let wrapped = wrap_text(painter, &editing.text, font_size, element.font_family, element.width);
                    let (_, h) = render::measure_text(painter, &wrapped, font_size, element.font_family, line_height);
                    if let Some(t) = self.document.scene.find_mut(&editing.id) {
                        t.text = Some(wrapped);
                        t.height = h;
                    }
                } else {
                    let (w, h) =
                        render::measure_text(painter, &editing.text, font_size, element.font_family, line_height);
                    if let Some(t) = self.document.scene.find_mut(&editing.id) {
                        let old_width = t.width;
                        t.width = w;
                        t.height = h;
                        match t.text_align.as_deref() {
                            Some("center") => t.x += (old_width - w) / 2.0,
                            Some("right") => t.x += old_width - w,
                            _ => {}
                        }
                    }
                }
            }
        }
        self.changed();
    }

    fn create_text_at(&mut self, x: f64, y: f64) {
        self.snapshot();
        let font_size = self.style.font_size;
        let element = new_element("text", x, y - font_size * 0.6, &self.style, &mut self.random);
        let id = element.id.clone();
        self.document.scene.elements.push(element);
        if let Some(t) = self.document.scene.find_mut(&id) {
            t.height = font_size * 1.25;
        }
        self.editing = Some(TextEditing {
            id: id.clone(),
            text: String::new(),
            focus_requested: false,
            original: None,
        });
        self.selection = vec![id];
    }

    fn touching_shape(&self, x: f64, y: f64, allowed: Option<&HashSet<String>>, exclude: &str) -> Option<String> {
        let tolerance = (LINK_TOUCH / self.camera.zoom) as f64;
        self.document
            .scene
            .elements
            .iter()
            .rev()
            .filter(|e| bindable(e) && e.id != exclude && allowed.is_none_or(|ids| ids.contains(&e.id)))
            .find(|e| {
                let (cx, cy) = e.center();
                let (lx, ly) = rotate(x, y, cx, cy, -e.angle);
                let (x1, y1, x2, y2) = e.local_bounds();
                let outside_x = (x1 - lx).max(lx - x2).max(0.0);
                let outside_y = (y1 - ly).max(ly - y2).max(0.0);
                let distance = if outside_x > 0.0 || outside_y > 0.0 {
                    outside_x.hypot(outside_y)
                } else {
                    (lx - x1).min(x2 - lx).min(ly - y1).min(y2 - ly)
                };
                distance <= tolerance
                    || anchors_of(e)
                        .iter()
                        .any(|(ax, ay)| (ax - x).hypot(ay - y) <= tolerance * 1.5)
            })
            .map(|e| e.id.clone())
    }

    fn attach_for(&self, linear: &Element, at_end: bool, ids: &HashSet<String>) -> Option<Attach> {
        let points = linear.points.as_ref()?;
        let point = if at_end { points.last()? } else { points.first()? };
        let (px, py) = (linear.x + point[0], linear.y + point[1]);
        let binding = if at_end {
            &linear.end_binding
        } else {
            &linear.start_binding
        };
        let target = Element::binding_target(binding)
            .filter(|id| ids.contains(id))
            .or_else(|| self.touching_shape(px, py, Some(ids), &linear.id))?;
        let element = self.document.scene.find(&target)?;
        let (x1, y1, x2, y2) = element.rotated_bounds();
        let (w, h) = ((x2 - x1).max(1e-6), (y2 - y1).max(1e-6));
        Some(Attach {
            element: target,
            u: (px - x1) / w,
            v: (py - y1) / h,
        })
    }

    fn collect_links(&self, ids: &HashSet<String>) -> Vec<Link> {
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| {
                !e.is_deleted && !ids.contains(&e.id) && !e.locked && matches!(e.kind.as_str(), "arrow" | "line")
            })
            .filter_map(|e| {
                let start = self.attach_for(e, false, ids);
                let end = self.attach_for(e, true, ids);
                (start.is_some() || end.is_some()).then(|| Link {
                    id: e.id.clone(),
                    x: e.x,
                    y: e.y,
                    points: e.points.clone().unwrap_or_default(),
                    start,
                    end,
                })
            })
            .collect()
    }

    fn apply_links(&mut self, links: &[Link]) {
        for link in links {
            let target = |attach: &Option<Attach>| -> Option<(f64, f64)> {
                let attach = attach.as_ref()?;
                let element = self.document.scene.find(&attach.element)?;
                let (x1, y1, x2, y2) = element.rotated_bounds();
                Some((x1 + attach.u * (x2 - x1), y1 + attach.v * (y2 - y1)))
            };
            let start = target(&link.start);
            let end = target(&link.end);
            let Some(element) = self.document.scene.find_mut(&link.id) else {
                continue;
            };
            let mut points = link.points.clone();
            element.x = link.x;
            element.y = link.y;
            if let Some((sx, sy)) = start
                && let Some(first) = points.first_mut()
            {
                *first = [sx - link.x, sy - link.y];
            }
            if let Some((ex, ey)) = end
                && let Some(last) = points.last_mut()
            {
                *last = [ex - link.x, ey - link.y];
            }
            element.points = Some(points);
            element.normalize_points();
            if element.elbowed == Some(true) {
                let id = link.id.clone();
                self.reroute(&id);
            }
        }
    }

    fn end_direction(&self, arrow: &Element, at_end: bool, point: (f64, f64)) -> Option<crate::elbow::Dir> {
        let binding = if at_end {
            &arrow.end_binding
        } else {
            &arrow.start_binding
        };
        let target =
            Element::binding_target(binding).or_else(|| self.touching_shape(point.0, point.1, None, &arrow.id))?;
        let element = self.document.scene.find(&target)?;
        Some(crate::elbow::side_of(point, element.rotated_bounds()))
    }

    fn reroute(&mut self, id: &str) {
        let Some(arrow) = self.document.scene.find(id).cloned() else {
            return;
        };
        if arrow.elbowed != Some(true) {
            return;
        }
        let Some(points) = arrow.points.as_ref() else {
            return;
        };
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let start = (arrow.x + first[0], arrow.y + first[1]);
        let end = (arrow.x + last[0], arrow.y + last[1]);
        let route = crate::elbow::route(
            start,
            self.end_direction(&arrow, false, start),
            end,
            self.end_direction(&arrow, true, end),
        );
        if let Some(e) = self.document.scene.find_mut(id) {
            e.points = Some(route.iter().map(|(x, y)| [x - start.0, y - start.1]).collect());
            e.x = start.0;
            e.y = start.1;
            e.normalize_points();
        }
    }

    fn midpoint_at(&self, pos: Pos2) -> Option<(String, usize, (f64, f64))> {
        let element = self.single_linear()?;
        if element.elbowed == Some(true) || element.locked {
            return None;
        }
        let points = element.points.as_deref()?;
        let (cx, cy) = element.center();
        points.windows(2).enumerate().find_map(|(i, w)| {
            let (mx, my) = (
                element.x + (w[0][0] + w[1][0]) / 2.0,
                element.y + (w[0][1] + w[1][1]) / 2.0,
            );
            let (x, y) = rotate(mx, my, cx, cy, element.angle);
            let screen = self.camera.to_screen(x, y);
            let long_enough = (self.camera.to_screen(element.x + w[0][0], element.y + w[0][1])
                - self.camera.to_screen(element.x + w[1][0], element.y + w[1][1]))
            .length()
                > 28.0;
            (long_enough && (screen - pos).length() <= HANDLE_SIZE).then(|| (element.id.clone(), i + 1, (mx, my)))
        })
    }

    fn promote_connected_line(&mut self, id: &str) {
        let Some(line) = self.document.scene.find(id).cloned() else {
            return;
        };
        let Some(points) = line.points.as_ref() else {
            return;
        };
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let touches = |p: &[f64; 2]| self.touching_shape(line.x + p[0], line.y + p[1], None, id).is_some();
        if points.len() != 2 || !(touches(first) || touches(last)) {
            return;
        }
        if let Some(e) = self.document.scene.find_mut(id) {
            e.kind = "arrow".into();
            e.start_arrowhead = Some(None);
            e.end_arrowhead = Some(None);
        }
    }

    fn sync_proposal(&mut self, host: &dyn Host) {
        let incoming = host.proposal(&self.path);
        match (incoming, &self.proposal) {
            (None, Some(_)) => self.proposal = None,
            (Some(p), current) if current.as_ref().is_none_or(|v| v.id != p.id || v.stale != p.stale) => {
                let format = crate::document::Format::for_path(&self.path);
                self.proposal = crate::review::build(&self.document, &p.id, &p.summary, p.stale, &p.content, format);
                self.proposal_hidden = false;
            }
            _ => {}
        }
    }

    fn focus_proposal(&mut self) {
        let Some(bounds) = self.proposal.as_ref().and_then(|v| v.bounds(&self.document)) else {
            return;
        };
        self.camera = Camera::fit(bounds, self.viewport, 80.0, self.camera.zoom.max(1.0));
    }

    fn proposal_bar(&mut self, ui: &mut Ui, area: Rect, host: &mut dyn Host) {
        let Some(view) = self.proposal.as_ref() else {
            return;
        };
        let palette = theme::Palette::of(ui.ctx());
        let width = 520.0f32.min(area.width() - 40.0);
        let rect = Rect::from_min_size(
            pos2(area.center().x - width / 2.0, area.min.y + 96.0),
            vec2(width, 52.0),
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let mut approve = false;
        let mut reject = false;
        let mut focus = false;
        let mut toggle = false;
        Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(12))
            .shadow(palette.lift_shadow())
            .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.45)))
            .inner_margin(Margin::symmetric(12, 8))
            .show(&mut child, |ui| {
                ui.set_width(width - 24.0);
                egui::containers::Sides::new().shrink_left().truncate().show(
                    ui,
                    |ui| {
                        ui.label(
                            RichText::new(icons::SPARKLE)
                                .font(theme::icon_fill(14.0))
                                .color(palette.accent),
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(t("excalidraw.editor.assistant_suggestion"))
                                        .font(theme::semibold(13.0))
                                        .color(palette.text),
                                )
                                .truncate(),
                            );
                            let detail = if view.stale {
                                tf(
                                    "excalidraw.editor.stale_suggestion",
                                    &[("changes", &view.description())],
                                )
                            } else {
                                view.description()
                            };
                            ui.add(
                                egui::Label::new(RichText::new(detail).font(theme::regular(11.5)).color(
                                    if view.stale {
                                        palette.orange
                                    } else {
                                        palette.text_secondary
                                    },
                                ))
                                .truncate(),
                            )
                            .on_hover_text(&view.summary);
                        });
                    },
                    |ui| {
                        if widgets::Button::primary(t("excalidraw.editor.approve"))
                            .icon(icons::CHECK)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            approve = true;
                        }
                        if widgets::Button::new(t("excalidraw.editor.reject"))
                            .icon(icons::X)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            reject = true;
                        }
                        let (icon, tip) = if self.proposal_hidden {
                            (icons::EYE, t("excalidraw.editor.show_preview"))
                        } else {
                            (icons::EYE_SLASH, t("excalidraw.editor.hide_preview"))
                        };
                        if widgets::icon_button(ui, icon, tip).clicked() {
                            toggle = true;
                        }
                        if widgets::icon_button(ui, icons::CORNERS_OUT, t("excalidraw.editor.go_to_changes")).clicked()
                        {
                            focus = true;
                        }
                    },
                );
            });
        if toggle {
            self.proposal_hidden = !self.proposal_hidden;
        }
        if focus {
            self.focus_proposal();
        }
        if reject && let Some(view) = self.proposal.take() {
            host.resolve_proposal(&view.id, false);
        }
        if approve && let Some(view) = self.proposal.take() {
            self.snapshot();
            let format = self.document.format;
            self.document = view.document;
            self.document.format = format;
            self.images.clear();
            self.changed();
            match self.save(host) {
                Ok(()) => host.resolve_proposal(&view.id, true),
                Err(err) => host.error(&err),
            }
        }
    }

    fn snap_targets(&self, moving: &HashSet<String>) -> Vec<crate::snap::Bounds> {
        let (vx1, vy1) = self.camera.to_scene(self.viewport.min);
        let (vx2, vy2) = self.camera.to_scene(self.viewport.max);
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| {
                !e.is_deleted
                    && !moving.contains(&e.id)
                    && e.container().is_none()
                    && !matches!(e.kind.as_str(), "arrow" | "line")
            })
            .map(|e| e.rotated_bounds())
            .filter(|b| b.2 >= vx1 && b.0 <= vx2 && b.3 >= vy1 && b.1 <= vy2)
            .collect()
    }

    fn draw_guides(&self, painter: &Painter) {
        let color = Color32::from_rgb(0xf2, 0x48, 0x22);
        let stroke = Stroke::new(1.0, color);
        for guide in &self.guides {
            match guide {
                crate::snap::Guide::Line { from, to, marks } => {
                    let a = self.camera.to_screen(from.0, from.1);
                    let b = self.camera.to_screen(to.0, to.1);
                    painter.line_segment([a, b], stroke);
                    for mark in marks {
                        let p = self.camera.to_screen(mark.0, mark.1);
                        painter.line_segment([p + vec2(-3.0, -3.0), p + vec2(3.0, 3.0)], stroke);
                        painter.line_segment([p + vec2(-3.0, 3.0), p + vec2(3.0, -3.0)], stroke);
                    }
                }
                crate::snap::Guide::Gap { from, to, value } => {
                    let a = self.camera.to_screen(from.0, from.1);
                    let b = self.camera.to_screen(to.0, to.1);
                    painter.line_segment([a, b], stroke);
                    let normal = (b - a).normalized().rot90() * 4.0;
                    painter.line_segment([a - normal, a + normal], stroke);
                    painter.line_segment([b - normal, b + normal], stroke);
                    let label = format!("{}", value.round() as i64);
                    let galley = painter.layout_no_wrap(label, theme::medium(10.5), Color32::WHITE);
                    let pill = Rect::from_center_size(a + (b - a) / 2.0, galley.size() + vec2(8.0, 4.0));
                    painter.rect_filled(pill, 4, color);
                    painter.galley(pill.min + vec2(4.0, 2.0), galley, Color32::WHITE);
                }
            }
        }
    }

    fn anchors_active(&self, modifiers: Modifiers) -> bool {
        modifiers.shift && (matches!(self.tool, Tool::Arrow | Tool::Line) || self.linear_drag_id().is_some())
    }

    fn linear_drag_id(&self) -> Option<String> {
        let id = match &self.drag {
            Drag::Create { id, .. } | Drag::Point { id, .. } => id,
            _ => return None,
        };
        self.document
            .scene
            .find(id)
            .filter(|e| matches!(e.kind.as_str(), "arrow" | "line"))
            .map(|e| e.id.clone())
    }

    fn anchor_targets(&self, x: f64, y: f64, exclude: Option<&str>) -> Vec<[(f64, f64); 4]> {
        let reach = (ANCHOR_REACH / self.camera.zoom) as f64;
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| bindable(e) && Some(e.id.as_str()) != exclude)
            .filter(|e| {
                let (x1, y1, x2, y2) = e.rotated_bounds();
                x >= x1 - reach && x <= x2 + reach && y >= y1 - reach && y <= y2 + reach
            })
            .map(anchors_of)
            .collect()
    }

    fn snap_anchor(&self, x: f64, y: f64, exclude: Option<&str>) -> Option<(f64, f64)> {
        let limit = (ANCHOR_SNAP / self.camera.zoom) as f64;
        self.anchor_targets(x, y, exclude)
            .into_iter()
            .flatten()
            .map(|(ax, ay)| ((ax - x).hypot(ay - y), (ax, ay)))
            .filter(|(distance, _)| *distance <= limit)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, anchor)| anchor)
    }

    fn draw_anchors(&self, painter: &Painter, hover: Option<Pos2>, modifiers: Modifiers) {
        if !self.anchors_active(modifiers) {
            return;
        }
        let Some(hover) = hover else {
            return;
        };
        let (x, y) = self.camera.to_scene(hover);
        let exclude = self.linear_drag_id();
        let snapped = self.snap_anchor(x, y, exclude.as_deref());
        let accent = Color32::from_rgb(0x69, 0x65, 0xdb);
        for anchor in self.anchor_targets(x, y, exclude.as_deref()).into_iter().flatten() {
            let pos = self.camera.to_screen(anchor.0, anchor.1);
            if snapped == Some(anchor) {
                painter.circle_filled(pos, 9.0, accent.gamma_multiply(0.22));
                painter.circle_filled(pos, 5.0, accent);
            } else {
                painter.circle_filled(pos, 4.5, Color32::WHITE);
                painter.circle_stroke(pos, 4.5, Stroke::new(1.5, accent));
            }
        }
    }

    fn paste_image(&mut self, image: &sooth_api::egui::ColorImage, host: &mut dyn Host) {
        let [width, height] = image.size;
        let pixels: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        let Some(buffer) = image::RgbaImage::from_raw(width as u32, height as u32, pixels) else {
            host.error(t("excalidraw.editor.invalid_clipboard_image"));
            return;
        };
        let mut bytes = Vec::new();
        if let Err(err) = buffer.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png) {
            host.error(&tf("excalidraw.editor.convert_image_failed", &[("error", &err)]));
            return;
        }
        let target = host.attachment_path(&pasted_image_name(chrono::Local::now()), &self.path);
        if let Err(err) = host.write(&target, &bytes) {
            host.error(&tf("excalidraw.editor.save_image_failed", &[("error", &err)]));
            return;
        }
        self.insert_image(&target, host);
    }

    fn import_image_files(&mut self, files: &[PathBuf], host: &mut dyn Host) {
        let root = host.vault_root().to_path_buf();
        for file in files {
            let target = match file.strip_prefix(&root) {
                Ok(inside) => inside.to_path_buf(),
                Err(_) => {
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| pasted_image_name(chrono::Local::now()));
                    let Ok(bytes) = std::fs::read(file) else {
                        host.error(&tf("excalidraw.editor.read_path_failed", &[("path", &file.display())]));
                        continue;
                    };
                    let target = host.attachment_path(&name, &self.path);
                    if let Err(err) = host.write(&target, &bytes) {
                        host.error(&tf("excalidraw.editor.save_image_failed", &[("error", &err)]));
                        continue;
                    }
                    target
                }
            };
            self.insert_image(&target, host);
        }
    }

    fn insert_image(&mut self, file: &Path, host: &mut dyn Host) {
        let absolute = host.vault_root().join(file);
        let (natural_w, natural_h) = image::image_dimensions(&absolute)
            .map(|(w, h)| (w as f64, h as f64))
            .unwrap_or((400.0, 300.0));
        let scale = (600.0 / natural_w.max(natural_h)).min(1.0);
        let (w, h) = (natural_w * scale, natural_h * scale);
        let file_id = random_file_id(&mut self.random);
        match self.document.format {
            Format::Markdown => {
                let link = host.link_text(file, &self.path);
                self.document.embedded.push((file_id.clone(), format!("[[{link}]]")));
            }
            Format::Json => {
                let Ok(bytes) = host.read(file) else {
                    host.error(t("excalidraw.editor.read_image_failed"));
                    return;
                };
                let mime = mime_for(file);
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                self.document.scene.files.insert(
                    file_id.clone(),
                    serde_json::json!({
                        "mimeType": mime,
                        "id": file_id,
                        "dataURL": format!("data:{mime};base64,{data}"),
                        "created": crate::scene::now_millis(),
                        "lastRetrieved": crate::scene::now_millis(),
                    }),
                );
            }
        }
        self.images
            .preload(&file_id, crate::images::Source::File(absolute.clone()));
        self.snapshot();
        let center = self
            .camera
            .to_scene(self.image_drop.take().unwrap_or(self.viewport.center()));
        let mut element = new_element(
            "image",
            center.0 - w / 2.0,
            center.1 - h / 2.0,
            &self.style,
            &mut self.random,
        );
        element.width = w;
        element.height = h;
        element.file_id = Some(Some(file_id));
        self.selection = vec![element.id.clone()];
        self.document.scene.elements.push(element);
        self.tool = Tool::Selection;
        self.changed();
    }

    fn bind_endpoint(&mut self, arrow_id: &str, at_end: bool) {
        let Some(arrow) = self.document.scene.find(arrow_id).cloned() else {
            return;
        };
        let points = arrow.points.clone().unwrap_or_default();
        let Some(point) = (if at_end { points.last() } else { points.first() }) else {
            return;
        };
        let (px, py) = (arrow.x + point[0], arrow.y + point[1]);
        let target = self
            .document
            .scene
            .elements
            .iter()
            .rev()
            .filter(|e| {
                !e.is_deleted
                    && e.id != arrow_id
                    && matches!(
                        e.kind.as_str(),
                        "rectangle" | "diamond" | "ellipse" | "text" | "image" | "frame"
                    )
            })
            .find(|e| e.container().is_none() && hit_element_area(e, px, py, 8.0))
            .map(|e| e.id.clone());
        let binding = target
            .as_ref()
            .map(|id| serde_json::json!({ "elementId": id, "focus": 0, "gap": 1 }));
        if let Some(a) = self.document.scene.find_mut(arrow_id) {
            let slot = if at_end {
                &mut a.end_binding
            } else {
                &mut a.start_binding
            };
            *slot = Some(binding.unwrap_or(Value::Null));
        }
        if let Some(target) = target
            && let Some(t) = self.document.scene.find_mut(&target)
        {
            t.add_bound(arrow_id, "arrow");
        }
    }

    fn autosave(&mut self, host: &mut dyn Host) {
        if self.dirty
            && matches!(self.drag, Drag::None)
            && self.editing.is_none()
            && self.last_change.elapsed() >= AUTOSAVE_DELAY
            && let Err(err) = self.save(host)
        {
            self.error = Some(err);
        }
    }

    fn fit(&mut self) {
        let bounds = render::scene_bounds(&self.document.scene).unwrap_or((-200.0, -150.0, 200.0, 150.0));
        self.camera = Camera::fit(bounds, self.viewport, 48.0, 1.0);
    }

    fn zoom_at(&mut self, factor: f32, anchor: Pos2) {
        let new_zoom = (self.camera.zoom * factor).clamp(0.05, 30.0);
        let scene = self.camera.to_scene(anchor);
        self.camera.zoom = new_zoom;
        self.camera.origin = anchor - vec2(scene.0 as f32 * new_zoom, scene.1 as f32 * new_zoom);
    }

    fn handle_keys(&mut self, ui: &Ui, painter: &Painter) {
        let events = ui.input(|i| i.events.clone());
        for event in &events {
            match event {
                Event::Copy => self.copy(ui.ctx()),
                Event::Cut => {
                    self.copy(ui.ctx());
                    self.delete_selection();
                }
                Event::Paste(text) if image_paths_in(text).is_empty() => self.paste(Some(text), painter),
                _ => {}
            }
        }
        let command = Modifiers::COMMAND;
        let shift_command = Modifiers::COMMAND | Modifiers::SHIFT;
        let consume = |modifiers: Modifiers, key: Key| ui.ctx().input_mut(|i| i.consume_key(modifiers, key));
        if consume(shift_command, Key::Z) || consume(command, Key::Y) {
            self.redo();
        } else if consume(command, Key::Z) {
            self.undo();
        }
        if consume(command, Key::A) {
            self.selection = self
                .document
                .scene
                .elements
                .iter()
                .filter(|e| !e.is_deleted && !e.locked && e.container().is_none())
                .map(|e| e.id.clone())
                .collect();
            self.tool = Tool::Selection;
        }
        if consume(command, Key::D) {
            self.duplicate();
        }
        if consume(shift_command, Key::CloseBracket) || consume(shift_command, Key::CloseCurlyBracket) {
            self.reorder(true, false);
        }
        if consume(shift_command, Key::OpenBracket) || consume(shift_command, Key::OpenCurlyBracket) {
            self.reorder(false, false);
        }
        if consume(command, Key::CloseBracket) {
            self.reorder(true, true);
        }
        if consume(command, Key::OpenBracket) {
            self.reorder(false, true);
        }
        if consume(Modifiers::SHIFT, Key::Num1) {
            self.fit();
        }
        if consume(command, Key::Plus) || consume(command, Key::Equals) {
            self.zoom_at(1.2, self.viewport.center());
        }
        if consume(command, Key::Minus) {
            self.zoom_at(1.0 / 1.2, self.viewport.center());
        }
        if consume(command, Key::Num0) {
            self.zoom_at(1.0 / self.camera.zoom, self.viewport.center());
        }
        if consume(Modifiers::NONE, Key::Delete) || consume(Modifiers::NONE, Key::Backspace) {
            self.delete_selection();
        }
        if consume(Modifiers::NONE, Key::Escape) {
            self.selection.clear();
            self.tool = Tool::Selection;
        }
        if consume(Modifiers::NONE, Key::Enter) {
            let selected: Vec<(String, String)> = self
                .selected_elements()
                .iter()
                .map(|e| (e.id.clone(), e.kind.clone()))
                .collect();
            if let [(id, kind)] = selected.as_slice() {
                if kind == "text" {
                    self.start_text_edit(id);
                } else if matches!(kind.as_str(), "rectangle" | "diamond" | "ellipse" | "arrow" | "line") {
                    self.edit_container_text(id, painter);
                }
            }
        }
        let nudges = [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ];
        for (key, dx, dy) in nudges {
            let step = if consume(Modifiers::SHIFT, key) {
                10.0
            } else if consume(Modifiers::NONE, key) {
                1.0
            } else {
                continue;
            };
            let ids: HashSet<String> = self
                .collect_with_bound_text(&self.selection.clone())
                .into_iter()
                .map(|e| e.id)
                .collect();
            if ids.is_empty() {
                continue;
            }
            self.snapshot();
            for element in self.document.scene.elements.iter_mut() {
                if ids.contains(&element.id) {
                    element.x += dx * step;
                    element.y += dy * step;
                    element.touch(&mut self.random);
                }
            }
            self.changed();
        }
        let tool_keys = [
            (Key::H, Tool::Hand),
            (Key::V, Tool::Selection),
            (Key::Num1, Tool::Selection),
            (Key::R, Tool::Rectangle),
            (Key::Num2, Tool::Rectangle),
            (Key::D, Tool::Diamond),
            (Key::Num3, Tool::Diamond),
            (Key::O, Tool::Ellipse),
            (Key::Num4, Tool::Ellipse),
            (Key::A, Tool::Arrow),
            (Key::Num5, Tool::Arrow),
            (Key::L, Tool::Line),
            (Key::Num6, Tool::Line),
            (Key::P, Tool::Freedraw),
            (Key::Num7, Tool::Freedraw),
            (Key::T, Tool::Text),
            (Key::Num8, Tool::Text),
            (Key::Num9, Tool::Image),
            (Key::E, Tool::Eraser),
            (Key::Num0, Tool::Eraser),
        ];
        for (key, tool) in tool_keys {
            if consume(Modifiers::NONE, key) {
                self.set_tool(tool);
            }
        }
    }

    fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        if tool != Tool::Selection {
            self.selection.clear();
        }
        if tool == Tool::Image {
            self.picker = Some(ImagePicker {
                query: String::new(),
                files: Vec::new(),
            });
        }
    }

    fn pointer(&mut self, ui: &Ui, response: &Response, painter: &Painter) {
        let (pressed_origin, hover, modifiers, middle_down, space_down) = ui.input(|i| {
            (
                i.pointer.press_origin(),
                i.pointer.hover_pos(),
                i.modifiers,
                i.pointer.middle_down(),
                i.key_down(Key::Space),
            )
        });
        if response.hovered() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            if zoom != 1.0
                && let Some(anchor) = hover
            {
                self.zoom_at(zoom, anchor);
            } else if scroll != Vec2::ZERO {
                if modifiers.shift && scroll.x == 0.0 {
                    self.camera.origin.x += scroll.y;
                } else {
                    self.camera.origin += scroll;
                }
            }
        }
        if response.is_pointer_button_down_on() || response.clicked() {
            response.request_focus();
        }
        let panning = self.tool == Tool::Hand || middle_down || space_down;
        if response.drag_started() {
            let start = pressed_origin.unwrap_or_else(|| response.interact_pointer_pos().unwrap_or_default());
            if panning {
                self.drag = Drag::Pan;
            } else {
                self.begin_drag(start, modifiers);
            }
        }
        if response.dragged() {
            let delta = response.drag_delta();
            if let Some(pos) = response.interact_pointer_pos() {
                self.update_drag(pos, delta, modifiers);
            }
        }
        if response.drag_stopped() {
            self.end_drag(painter);
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && matches!(self.tool, Tool::Selection | Tool::Text)
        {
            let (x, y) = self.camera.to_scene(pos);
            match self.element_at(x, y).or_else(|| self.container_at(x, y)) {
                Some(id) => {
                    let kind = self
                        .document
                        .scene
                        .find(&id)
                        .map(|e| e.kind.clone())
                        .unwrap_or_default();
                    if kind == "text" {
                        self.start_text_edit(&id);
                    } else if matches!(kind.as_str(), "rectangle" | "diamond" | "ellipse" | "arrow" | "line") {
                        self.edit_container_text(&id, painter);
                    }
                }
                None => self.create_text_at(x, y),
            }
            return;
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let (x, y) = self.camera.to_scene(pos);
            match self.tool {
                Tool::Selection => match self.element_at(x, y) {
                    Some(id) => self.select(&id, modifiers.shift),
                    None => {
                        if !modifiers.shift {
                            self.selection.clear();
                        }
                    }
                },
                Tool::Text => {
                    match self.element_at(x, y) {
                        Some(id) if self.document.scene.find(&id).is_some_and(|e| e.kind == "text") => {
                            self.start_text_edit(&id)
                        }
                        Some(id)
                            if self
                                .document
                                .scene
                                .find(&id)
                                .is_some_and(|e| matches!(e.kind.as_str(), "rectangle" | "diamond" | "ellipse")) =>
                        {
                            self.edit_container_text(&id, painter)
                        }
                        _ => self.create_text_at(x, y),
                    }
                    self.tool = Tool::Selection;
                }
                Tool::Eraser => {
                    if let Some(id) = self.element_at(x, y) {
                        self.snapshot();
                        self.delete_ids(&[id]);
                        self.changed();
                    }
                }
                Tool::Image => {
                    self.picker.get_or_insert(ImagePicker {
                        query: String::new(),
                        files: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        if response.secondary_clicked() {
            self.tool = Tool::Selection;
            if let Some(pos) = response.interact_pointer_pos() {
                let (x, y) = self.camera.to_scene(pos);
                if let Some(id) = self.element_at(x, y)
                    && !self.selection.contains(&id)
                {
                    self.selection = vec![id];
                }
            }
        }
        let cursor = match (&self.drag, self.tool) {
            (Drag::Pan, _) => Some(CursorIcon::Grabbing),
            (_, Tool::Hand) => Some(CursorIcon::Grab),
            (_, Tool::Text) => Some(CursorIcon::Text),
            (_, Tool::Selection) => hover.and_then(|p| {
                self.handle_at(p).map(|h| h.cursor()).or_else(|| {
                    let (x, y) = self.camera.to_scene(p);
                    self.element_at(x, y).map(|_| CursorIcon::Move)
                })
            }),
            (_, Tool::Eraser) => Some(CursorIcon::Crosshair),
            _ => Some(CursorIcon::Crosshair),
        };
        if response.hovered()
            && let Some(cursor) = cursor
        {
            ui.ctx().set_cursor_icon(cursor);
        }
    }

    fn handle_at(&self, pos: Pos2) -> Option<Handle> {
        if self.single_linear().is_some() {
            return None;
        }
        let rect = self.selection_screen_rect()?;
        if self.selection.len() == 1 && self.document.scene.find(&self.selection[0]).is_some_and(|e| e.locked) {
            return None;
        }
        Handle::ALL
            .into_iter()
            .find(|h| (h.position(rect) - pos).length() <= HANDLE_SIZE)
    }

    fn point_at(&self, pos: Pos2) -> Option<(String, usize)> {
        let element = self.single_linear()?;
        let points = element.points.as_deref()?;
        let (cx, cy) = element.center();
        points.iter().enumerate().find_map(|(i, p)| {
            let (x, y) = rotate(element.x + p[0], element.y + p[1], cx, cy, element.angle);
            ((self.camera.to_screen(x, y) - pos).length() <= HANDLE_SIZE).then(|| (element.id.clone(), i))
        })
    }

    fn begin_drag(&mut self, start: Pos2, modifiers: Modifiers) {
        let (x, y) = self.camera.to_scene(start);
        self.drag_changed = false;
        match self.tool {
            Tool::Selection => {
                if let Some((id, index)) = self.point_at(start) {
                    let elbow_middle = self.document.scene.find(&id).is_some_and(|e| {
                        e.elbowed == Some(true) && index != 0 && index + 1 != e.points.as_ref().map_or(0, Vec::len)
                    });
                    if !elbow_middle {
                        self.snapshot();
                        self.drag = Drag::Point { id, index };
                        return;
                    }
                }
                if let Some((id, index, (mx, my))) = self.midpoint_at(start) {
                    self.snapshot();
                    if let Some(e) = self.document.scene.find_mut(&id)
                        && let Some(points) = e.points.as_mut()
                    {
                        points.insert(index, [mx - e.x, my - e.y]);
                    }
                    self.drag = Drag::Point { id, index };
                    return;
                }
                if let Some(handle) = self.handle_at(start) {
                    self.snapshot();
                    let bounds = self.selection_bounds().unwrap_or_default();
                    let originals = self.collect_with_bound_text(&self.selection.clone());
                    let ids: HashSet<String> = originals.iter().map(|e| e.id.clone()).collect();
                    let links = self.collect_links(&ids);
                    self.drag = Drag::Resize {
                        handle,
                        bounds,
                        originals,
                        links,
                    };
                    return;
                }
                let hit = self.element_at(x, y);
                match hit {
                    Some(id) => {
                        if !self.selection.contains(&id) {
                            self.select(&id, modifiers.shift);
                        }
                        self.begin_move(x, y);
                    }
                    None => {
                        if !modifiers.shift {
                            self.selection.clear();
                        }
                        self.drag = Drag::BoxSelect { start, current: start };
                    }
                }
            }
            Tool::Eraser => {
                self.snapshot();
                self.drag = Drag::Erase;
            }
            Tool::Text | Tool::Image | Tool::Hand => {}
            tool => {
                let Some(kind) = tool.element_kind() else {
                    return;
                };
                self.snapshot();
                let (x, y) = if modifiers.shift && matches!(kind, "arrow" | "line") {
                    self.snap_anchor(x, y, None).unwrap_or((x, y))
                } else {
                    (x, y)
                };
                let element = new_element(kind, x, y, &self.style, &mut self.random);
                let id = element.id.clone();
                self.document.scene.elements.push(element);
                self.selection = vec![id.clone()];
                self.drag = Drag::Create { id, start: (x, y) };
            }
        }
    }

    fn begin_move(&mut self, x: f64, y: f64) {
        let moving = self.collect_with_bound_text(&self.selection.clone());
        let moving_ids: HashSet<String> = moving.iter().map(|e| e.id.clone()).collect();
        let originals: Vec<(String, f64, f64)> = moving
            .iter()
            .filter(|e| !e.locked)
            .map(|e| (e.id.clone(), e.x, e.y))
            .collect();
        let links = self.collect_links(&moving_ids);
        let bounds = moving
            .iter()
            .filter(|e| e.container().is_none() && !e.locked)
            .map(|e| e.rotated_bounds())
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        self.snapshot();
        self.drag = Drag::Move {
            start: (x, y),
            originals,
            links,
            bounds,
            ids: moving_ids,
        };
    }

    fn update_drag(&mut self, pos: Pos2, delta: Vec2, modifiers: Modifiers) {
        let elbow = self
            .linear_drag_id()
            .filter(|id| self.document.scene.find(id).is_some_and(|e| e.elbowed == Some(true)));
        self.update_drag_inner(pos, delta, modifiers);
        if let Some(id) = elbow {
            self.reroute(&id);
        }
    }

    fn update_drag_inner(&mut self, pos: Pos2, delta: Vec2, modifiers: Modifiers) {
        let (x, y) = self.camera.to_scene(pos);
        let anchor = if modifiers.shift {
            self.linear_drag_id().and_then(|id| self.snap_anchor(x, y, Some(&id)))
        } else {
            None
        };
        match &mut self.drag {
            Drag::None => {}
            Drag::Pan => {
                self.camera.origin += delta;
            }
            Drag::BoxSelect { current, .. } => {
                *current = pos;
            }
            Drag::Erase => {
                if let Some(id) = self.element_at(x, y) {
                    self.delete_ids(&[id]);
                    self.drag_changed = true;
                }
            }
            Drag::Create { id, start } => {
                let (sx, sy) = *start;
                let id = id.clone();
                self.drag_changed = true;
                let Some(element) = self.document.scene.find_mut(&id) else {
                    return;
                };
                match element.kind.as_str() {
                    "line" | "arrow" => {
                        let (mut dx, mut dy) = match anchor {
                            Some((ax, ay)) => (ax - sx, ay - sy),
                            None => (x - sx, y - sy),
                        };
                        if modifiers.shift && anchor.is_none() {
                            let angle = dy.atan2(dx);
                            let snapped =
                                (angle / (std::f64::consts::PI / 12.0)).round() * (std::f64::consts::PI / 12.0);
                            let length = (dx * dx + dy * dy).sqrt();
                            dx = length * snapped.cos();
                            dy = length * snapped.sin();
                        }
                        element.points = Some(vec![[0.0, 0.0], [dx, dy]]);
                        element.width = dx.abs();
                        element.height = dy.abs();
                    }
                    "freedraw" => {
                        let points = element.points.get_or_insert_with(Vec::new);
                        let local = [x - element.x, y - element.y];
                        let far_enough = points.last().is_none_or(|l| {
                            (l[0] - local[0]).abs() + (l[1] - local[1]).abs() > 0.5 / self.camera.zoom as f64
                        });
                        if far_enough {
                            points.push(local);
                        }
                        let (x1, y1, x2, y2) = element.points_bounds();
                        element.width = x2 - x1;
                        element.height = y2 - y1;
                    }
                    _ => {
                        let (mut w, mut h) = (x - sx, y - sy);
                        if modifiers.shift {
                            let side = w.abs().max(h.abs());
                            w = side * w.signum();
                            h = side * h.signum();
                        }
                        element.x = if w < 0.0 { sx + w } else { sx };
                        element.y = if h < 0.0 { sy + h } else { sy };
                        element.width = w.abs();
                        element.height = h.abs();
                    }
                }
            }
            Drag::Move {
                start,
                originals,
                links,
                bounds,
                ids,
            } => {
                let (mut dx, mut dy) = (x - start.0, y - start.1);
                let originals = originals.clone();
                let links = links.clone();
                let bounds = *bounds;
                let ids = ids.clone();
                self.drag_changed = true;
                self.guides.clear();
                if let Some(bounds) = bounds
                    && !modifiers.command
                {
                    let moved = (bounds.0 + dx, bounds.1 + dy, bounds.2 + dx, bounds.3 + dy);
                    let snap = crate::snap::snap_move(
                        moved,
                        &self.snap_targets(&ids),
                        (SNAP_DISTANCE / self.camera.zoom) as f64,
                    );
                    dx += snap.dx;
                    dy += snap.dy;
                    self.guides = snap.guides;
                }
                for (id, ox, oy) in originals {
                    if let Some(element) = self.document.scene.find_mut(&id) {
                        element.x = ox + dx;
                        element.y = oy + dy;
                    }
                }
                self.apply_links(&links);
            }
            Drag::Point { id, index } => {
                let (id, index) = (id.clone(), *index);
                self.drag_changed = true;
                let (x, y) = anchor.unwrap_or((x, y));
                if let Some(element) = self.document.scene.find_mut(&id) {
                    let (cx, cy) = element.center();
                    let (lx, ly) = rotate(x, y, cx, cy, -element.angle);
                    if let Some(points) = element.points.as_mut()
                        && index < points.len()
                    {
                        points[index] = [lx - element.x, ly - element.y];
                    }
                    element.normalize_points();
                }
            }
            Drag::Resize {
                handle,
                bounds,
                originals,
                links,
            } => {
                let (handle, bounds, originals, links) = (*handle, *bounds, originals.clone(), links.clone());
                self.drag_changed = true;
                self.resize(handle, bounds, &originals, x, y, modifiers.shift);
                self.apply_links(&links);
            }
        }
    }

    fn drag_is_resize(&self) -> bool {
        matches!(self.drag, Drag::Resize { .. })
    }

    fn resize(
        &mut self,
        handle: Handle,
        bounds: (f64, f64, f64, f64),
        originals: &[Element],
        x: f64,
        y: f64,
        keep_ratio: bool,
    ) {
        let (mut x1, mut y1, mut x2, mut y2) = bounds;
        let (mx, my) = handle.moves();
        match mx {
            1 => x2 = x.max(x1 + 1.0),
            -1 => x1 = x.min(x2 - 1.0),
            _ => {}
        }
        match my {
            1 => y2 = y.max(y1 + 1.0),
            -1 => y1 = y.min(y2 - 1.0),
            _ => {}
        }
        let width = (bounds.2 - bounds.0).max(1e-6);
        let height = (bounds.3 - bounds.1).max(1e-6);
        let mut sx = if mx != 0 { (x2 - x1) / width } else { 1.0 };
        let mut sy = if my != 0 { (y2 - y1) / height } else { 1.0 };
        let only_text_or_image = originals
            .iter()
            .filter(|e| e.container().is_none())
            .all(|e| matches!(e.kind.as_str(), "text" | "image"));
        let only_text = originals
            .iter()
            .filter(|e| e.container().is_none())
            .all(|e| e.kind == "text");
        if only_text && mx != 0 && my == 0 {
            let origin_x = if mx == -1 { x1 } else { bounds.0 };
            let mut wrap = Vec::new();
            for original in originals.iter().filter(|e| e.container().is_none()) {
                if let Some(element) = self.document.scene.find_mut(&original.id) {
                    element.x = origin_x + (original.x - bounds.0) * sx;
                    element.width = (original.width * sx).max(original.font_size.unwrap_or(20.0));
                    element.auto_resize = Some(false);
                    wrap.push(original.id.clone());
                }
            }
            self.pending_wrap = wrap;
            return;
        }
        if (keep_ratio || only_text_or_image) && mx != 0 && my != 0 {
            let s = sx.max(sy);
            sx = s;
            sy = s;
            if mx == -1 {
                x1 = bounds.2 - width * s;
            }
            if my == -1 {
                y1 = bounds.3 - height * s;
            }
        } else if only_text_or_image && (mx == 0 || my == 0) {
            let s = if mx != 0 { sx } else { sy };
            sx = s;
            sy = s;
        }
        let origin_x = if mx == -1 { x1 } else { bounds.0 };
        let origin_y = if my == -1 { y1 } else { bounds.1 };
        let mut containers = Vec::new();
        for original in originals {
            if original.container().is_some() {
                continue;
            }
            let Some(element) = self.document.scene.find_mut(&original.id) else {
                continue;
            };
            element.x = origin_x + (original.x - bounds.0) * sx;
            element.y = origin_y + (original.y - bounds.1) * sy;
            if let Some(points) = &original.points {
                element.points = Some(points.iter().map(|p| [p[0] * sx, p[1] * sy]).collect());
                let (px1, py1, px2, py2) = element.points_bounds();
                element.width = px2 - px1;
                element.height = py2 - py1;
            } else {
                element.width = original.width * sx;
                element.height = original.height * sy;
            }
            if element.kind == "text" {
                element.font_size = original.font_size.map(|f| (f * sy).max(1.0));
            }
            if element.bound_text_id().is_some() {
                containers.push(element.id.clone());
            }
        }
        self.pending_layout = containers;
    }

    fn end_drag(&mut self, painter: &Painter) {
        self.guides.clear();
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        match drag {
            Drag::BoxSelect { start, current } => {
                let rect = Rect::from_two_pos(start, current);
                let (x1, y1) = self.camera.to_scene(rect.min);
                let (x2, y2) = self.camera.to_scene(rect.max);
                let mut ids: Vec<String> = Vec::new();
                for element in &self.document.scene.elements {
                    if element.is_deleted || element.locked || element.container().is_some() {
                        continue;
                    }
                    let b = element.rotated_bounds();
                    if b.0 >= x1 && b.1 >= y1 && b.2 <= x2 && b.3 <= y2 {
                        ids.push(element.id.clone());
                    }
                }
                for id in ids {
                    for expanded in self.expand_groups(&id) {
                        if !self.selection.contains(&expanded) {
                            self.selection.push(expanded);
                        }
                    }
                }
            }
            Drag::Create { id, .. } => {
                let element = self.document.scene.find(&id).cloned();
                let Some(element) = element else {
                    return;
                };
                let too_small = match element.kind.as_str() {
                    "freedraw" => false,
                    "line" | "arrow" => element.width.hypot(element.height) < 2.0,
                    _ => element.width < 2.0 && element.height < 2.0,
                };
                if too_small {
                    self.document.scene.elements.retain(|e| e.id != id);
                    self.undo.pop();
                    self.selection.clear();
                    return;
                }
                if element.kind == "freedraw"
                    && let Some(e) = self.document.scene.find_mut(&id)
                {
                    e.normalize_points();
                    e.last_committed_point = Some(
                        e.points
                            .as_ref()
                            .and_then(|p| p.last())
                            .map(|p| serde_json::json!(p))
                            .unwrap_or(Value::Null),
                    );
                }
                if element.kind == "line" {
                    self.promote_connected_line(&id);
                }
                if self.document.scene.find(&id).is_some_and(|e| e.kind == "arrow") {
                    self.bind_endpoint(&id, false);
                    self.bind_endpoint(&id, true);
                    self.reroute(&id);
                }
                self.tool = Tool::Selection;
                self.changed();
            }
            Drag::Point { id, index } => {
                if self.document.scene.find(&id).is_some_and(|e| e.kind == "line") {
                    self.promote_connected_line(&id);
                }
                let (is_arrow, count) = self
                    .document
                    .scene
                    .find(&id)
                    .map(|e| (e.kind == "arrow", e.points.as_ref().map_or(0, Vec::len)))
                    .unwrap_or((false, 0));
                if is_arrow && (index == 0 || index + 1 == count) {
                    self.bind_endpoint(&id, index + 1 == count);
                    self.reroute(&id);
                }
                self.finish_change(&[id]);
            }
            Drag::Move { originals, .. } => {
                let ids: Vec<String> = originals.into_iter().map(|o| o.0).collect();
                self.finish_change(&ids);
            }
            Drag::Resize { originals, .. } => {
                let containers = std::mem::take(&mut self.pending_layout);
                for container in containers {
                    self.layout_bound_text(&container, painter);
                }
                let ids: Vec<String> = originals.into_iter().map(|o| o.id).collect();
                self.finish_change(&ids);
            }
            Drag::Erase => {
                if self.drag_changed {
                    self.changed();
                } else {
                    self.undo.pop();
                }
            }
            Drag::Pan | Drag::None => {}
        }
    }

    fn finish_change(&mut self, ids: &[String]) {
        if !self.drag_changed {
            self.undo.pop();
            return;
        }
        for id in ids {
            if let Some(element) = self.document.scene.find_mut(id) {
                element.touch(&mut self.random);
            }
        }
        self.changed();
    }

    fn draw_overlay(&self, painter: &Painter) {
        let palette = theme::Palette::of(painter.ctx());
        let accent = Color32::from_rgb(0x69, 0x65, 0xdb);
        let stroke = Stroke::new(1.0, accent);
        if let Drag::BoxSelect { start, current } = &self.drag {
            let rect = Rect::from_two_pos(*start, *current);
            painter.rect_filled(rect, 0, accent.gamma_multiply(0.08));
            painter.rect_stroke(rect, 0, stroke, StrokeKind::Inside);
        }
        if self.selection.is_empty() || matches!(self.drag, Drag::Create { .. }) {
            return;
        }
        if self.selection.len() > 1 {
            for element in self.selected_elements() {
                let (x1, y1, x2, y2) = element.rotated_bounds();
                let rect = Rect::from_two_pos(self.camera.to_screen(x1, y1), self.camera.to_screen(x2, y2)).expand(2.0);
                painter.rect_stroke(
                    rect,
                    0,
                    Stroke::new(1.0, accent.gamma_multiply(0.5)),
                    StrokeKind::Outside,
                );
            }
        }
        if let Some(element) = self.single_linear() {
            let (cx, cy) = element.center();
            let points = element.points.as_deref().unwrap_or(&[]);
            let elbow = element.elbowed == Some(true);
            for (index, p) in points.iter().enumerate() {
                if elbow && index != 0 && index + 1 != points.len() {
                    continue;
                }
                let (x, y) = rotate(element.x + p[0], element.y + p[1], cx, cy, element.angle);
                let center = self.camera.to_screen(x, y);
                painter.circle(center, 5.0, palette.surface, Stroke::new(1.5, accent));
            }
            if !elbow && !element.locked {
                for w in points.windows(2) {
                    let a = self.camera.to_screen(element.x + w[0][0], element.y + w[0][1]);
                    let b = self.camera.to_screen(element.x + w[1][0], element.y + w[1][1]);
                    if (a - b).length() <= 28.0 {
                        continue;
                    }
                    let (mx, my) = (
                        element.x + (w[0][0] + w[1][0]) / 2.0,
                        element.y + (w[0][1] + w[1][1]) / 2.0,
                    );
                    let (x, y) = rotate(mx, my, cx, cy, element.angle);
                    painter.circle(
                        self.camera.to_screen(x, y),
                        3.5,
                        accent.gamma_multiply(0.35),
                        Stroke::new(1.0, accent),
                    );
                }
            }
            return;
        }
        let Some(rect) = self.selection_screen_rect() else {
            return;
        };
        let single = self.selected_elements();
        if single.len() == 1 && single[0].angle != 0.0 {
            let element = single[0];
            let (x1, y1, x2, y2) = element.local_bounds();
            let (cx, cy) = element.center();
            let corners: Vec<Pos2> = [(x1, y1), (x2, y1), (x2, y2), (x1, y2)]
                .iter()
                .map(|&(x, y)| {
                    let (rx, ry) = rotate(x, y, cx, cy, element.angle);
                    self.camera.to_screen(rx, ry)
                })
                .collect();
            painter.add(egui::Shape::closed_line(
                corners,
                Stroke::new(1.0, accent.gamma_multiply(0.6)),
            ));
        }
        painter.rect_stroke(rect, 0, stroke, StrokeKind::Inside);
        let locked = single.len() == 1 && single[0].locked;
        if locked {
            return;
        }
        for handle in Handle::ALL {
            let center = handle.position(rect);
            let square = Rect::from_center_size(center, Vec2::splat(HANDLE_SIZE));
            painter.rect_filled(square, 2, palette.surface);
            painter.rect_stroke(square, 2, stroke, StrokeKind::Inside);
        }
    }

    fn text_overlay(&mut self, ui: &mut Ui, painter: &Painter, dark: bool) {
        let Some(editing) = self.editing.as_ref() else {
            return;
        };
        let Some(element) = self.document.scene.find(&editing.id).cloned() else {
            self.editing = None;
            return;
        };
        let font_size = element.font_size.unwrap_or(20.0) as f32 * self.camera.zoom;
        let font = render::font_for(element.font_family, render::quantized_font(font_size.max(6.0)));
        let container = element.container().and_then(|c| self.document.scene.find(c)).cloned();
        let rect = match &container {
            Some(c) => {
                let factor = match c.kind.as_str() {
                    "ellipse" => std::f64::consts::FRAC_1_SQRT_2,
                    "diamond" => 0.5,
                    _ => 1.0,
                };
                let (x1, y1, x2, y2) = c.local_bounds();
                let scene_font = element.font_size.unwrap_or(20.0);
                let inner_width =
                    (((x2 - x1) * factor - BOUND_PADDING * 2.0).max(scene_font) as f32) * self.camera.zoom;
                let sample = if editing.text.is_empty() {
                    " ".to_string()
                } else {
                    editing.text.clone()
                };
                let height = painter
                    .layout(sample, font.clone(), Color32::WHITE, inner_width)
                    .size()
                    .y
                    .max(font_size);
                let center = self.camera.to_screen((x1 + x2) / 2.0, (y1 + y2) / 2.0);
                let inset = ((y2 - y1) * (1.0 - factor) / 2.0 + BOUND_PADDING) as f32 * self.camera.zoom;
                let top = match element.vertical_align.as_deref() {
                    Some("top") => self.camera.to_screen(x1, y1).y + inset,
                    Some("bottom") => self.camera.to_screen(x1, y2).y - inset - height,
                    _ => center.y - height / 2.0,
                };
                Rect::from_min_size(pos2(center.x - inner_width / 2.0, top), vec2(inner_width, height))
            }
            None => {
                let top_left = self.camera.to_screen(element.x, element.y);
                Rect::from_min_size(
                    top_left,
                    vec2(
                        (element.width as f32 * self.camera.zoom).max(160.0) + font_size,
                        (element.height as f32 * self.camera.zoom).max(font_size * 1.4),
                    ),
                )
            }
        };
        let color = {
            let c = render::parse_color(&element.stroke_color);
            if dark { render::dark_filter(c) } else { c }
        };
        let id = Id::unique(("excalidraw-text", &editing.id));
        let align = match element.text_align.as_deref() {
            Some("center") => Align2::CENTER_TOP,
            Some("right") => Align2::RIGHT_TOP,
            _ => Align2::LEFT_TOP,
        };
        let mut commit = false;
        let editing = self.editing.as_mut().expect("editing present");
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.expand(4.0))
                .layout(Layout::top_down(Align::Min)),
        );
        let background = theme::Palette::of(ui.ctx()).surface.gamma_multiply(0.0);
        let output = TextEdit::multiline(&mut editing.text)
            .id(id)
            .font(font)
            .text_color(color)
            .frame(Frame::NONE)
            .background_color(background)
            .align(align)
            .margin(Margin::ZERO)
            .desired_width(rect.width())
            .desired_rows(1)
            .show(&mut child);
        painter.rect_stroke(
            output.response.rect.expand(3.0),
            3,
            Stroke::new(1.0, Color32::from_rgb(0x69, 0x65, 0xdb)),
            StrokeKind::Outside,
        );
        if !editing.focus_requested {
            output.response.request_focus();
            editing.focus_requested = true;
        }
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        if escape || (editing.focus_requested && output.response.lost_focus()) {
            commit = true;
        }
        if commit {
            self.commit_text(painter);
        }
    }

    fn context_menu(&mut self, response: &Response) {
        let mut action = None;
        let selected: Vec<&Element> = self.selected_elements();
        let has_selection = !selected.is_empty();
        let locked = has_selection && selected.iter().all(|e| e.locked);
        egui::Popup::context_menu(response).show(|ui| {
            ui.set_max_width(260.0);
            if !has_selection {
                ui.label(
                    egui::RichText::new(t("excalidraw.editor.right_click_hint"))
                        .font(theme::regular(12.0))
                        .color(theme::Palette::of(ui.ctx()).text_secondary),
                );
                return;
            }
            let items = [
                (
                    icons::ARROW_LINE_UP,
                    t("excalidraw.editor.menu_bring_to_front"),
                    MenuAction::Order(true, false),
                ),
                (
                    icons::ARROW_UP,
                    t("excalidraw.editor.menu_bring_forward"),
                    MenuAction::Order(true, true),
                ),
                (
                    icons::ARROW_DOWN,
                    t("excalidraw.editor.menu_send_backward"),
                    MenuAction::Order(false, true),
                ),
                (
                    icons::ARROW_LINE_DOWN,
                    t("excalidraw.editor.menu_send_to_back"),
                    MenuAction::Order(false, false),
                ),
            ];
            for (icon, label, item) in items {
                if widgets::menu_item(ui, icon, label, false) {
                    action = Some(item);
                }
            }
            ui.separator();
            if widgets::menu_item(ui, icons::COPY, t("excalidraw.editor.menu_duplicate"), false) {
                action = Some(MenuAction::Duplicate);
            }
            let (lock_icon, lock_label) = if locked {
                (icons::LOCK_OPEN, t("excalidraw.editor.unlock"))
            } else {
                (icons::LOCK, t("excalidraw.editor.lock"))
            };
            if widgets::menu_item(ui, lock_icon, lock_label, false) {
                action = Some(MenuAction::Lock(!locked));
            }
            if widgets::menu_item(ui, icons::TRASH, t("excalidraw.editor.menu_delete"), true) {
                action = Some(MenuAction::Delete);
            }
        });
        match action {
            Some(MenuAction::Order(front, step)) => self.reorder(front, step),
            Some(MenuAction::Duplicate) => self.duplicate(),
            Some(MenuAction::Lock(lock)) => self.apply(false, |e| e.locked = lock),
            Some(MenuAction::Delete) => self.delete_selection(),
            None => {}
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, area: Rect, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let width = tools().len() as f32 * 34.0 + 16.0 + 108.0;
        let shown = Rect::from_center_size(pos2(area.center().x, area.top() + 30.0), vec2(width, 44.0));
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p));
        let near_top =
            hover.is_some_and(|p| p.y < area.top() + 64.0 && (p.x - area.center().x).abs() < width / 2.0 + 80.0);
        let over_bar = hover.is_some_and(|p| shown.expand(10.0).contains(p));
        let busy = !matches!(self.drag, Drag::None);
        let visible = self.toolbar_pinned || ((near_top || over_bar) && !busy);
        let shown_amount =
            ui.ctx()
                .animate_bool_with_time(Id::unique(("excalidraw-toolbar", &self.path)), visible, 0.15);
        if shown_amount <= 0.0 {
            let handle = Rect::from_center_size(pos2(area.center().x, area.top() + 7.0), vec2(56.0, 5.0));
            ui.painter().rect_filled(handle, 3, palette.separator);
            return;
        }
        let rect = shown.translate(vec2(0.0, -(1.0 - shown_amount) * 56.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_opacity(shown_amount);
        let frame = Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(12))
            .shadow(palette.lift_shadow())
            .stroke(Stroke::new(1.0, palette.separator))
            .inner_margin(Margin::symmetric(8, 6));
        frame.show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tool, icon, label, shortcut) in tools() {
                let selected = self.tool == tool;
                let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                if selected {
                    ui.painter().rect_filled(rect, 8, palette.accent_soft);
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 8, palette.fill);
                }
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon,
                    if selected {
                        theme::icon_fill(16.0)
                    } else {
                        theme::regular(16.0)
                    },
                    if selected { palette.accent } else { palette.text },
                );
                if response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!("{label} ({shortcut})"))
                    .clicked()
                {
                    self.set_tool(tool);
                }
            }
            let (sep, _) = ui.allocate_exact_size(vec2(9.0, 24.0), Sense::hover());
            ui.painter()
                .vline(sep.center().x, sep.y_range(), Stroke::new(1.0, palette.separator));
            let dark = self.document.scene.is_dark();
            let theme_icon = if dark { icons::SUN } else { icons::MOON };
            if widgets::icon_button_ex(ui, theme_icon, t("excalidraw.editor.toggle_theme"), 30.0, None).clicked() {
                self.document.scene.set_dark(!dark);
                self.changed();
            }
            let (icon, tip, color) = if self.dirty {
                (icons::FLOPPY_DISK, t("excalidraw.editor.save_now"), palette.orange)
            } else {
                (icons::CHECK_CIRCLE, t("excalidraw.editor.saved"), palette.green)
            };
            if widgets::icon_button_ex(ui, icon, tip, 30.0, Some(color)).clicked()
                && let Err(err) = self.save(host)
            {
                host.error(&err);
            }
            let pinned = self.toolbar_pinned;
            let (pin_tip, pin_color) = if pinned {
                (t("excalidraw.editor.unpin_toolbar"), Some(palette.accent))
            } else {
                (t("excalidraw.editor.pin_toolbar"), None)
            };
            if widgets::icon_button_ex(ui, icons::PUSH_PIN, pin_tip, 30.0, pin_color).clicked() {
                self.toolbar_pinned = !pinned;
                crate::config::set_toolbar_pinned(host, self.toolbar_pinned);
            }
        });
    }

    fn properties(&mut self, ui: &mut Ui, area: Rect, painter: &Painter) {
        let creating = self.tool.element_kind().is_some();
        if self.selection.is_empty() && !creating {
            return;
        }
        let palette = theme::Palette::of(ui.ctx());
        let selected: Vec<Element> = self.selected_elements().into_iter().cloned().collect();
        let kinds: HashSet<String> = if selected.is_empty() {
            self.tool.element_kind().map(|k| k.to_string()).into_iter().collect()
        } else {
            selected.iter().map(|e| e.kind.clone()).collect()
        };
        let first = selected.first().cloned();
        let has_text = kinds.contains("text") || selected.iter().any(|e| e.bound_text_id().is_some());
        let has_shape = kinds
            .iter()
            .any(|k| matches!(k.as_str(), "rectangle" | "diamond" | "ellipse" | "line" | "freedraw"));
        let has_arrow = kinds.contains("arrow");
        let only_images = kinds.iter().all(|k| k == "image");
        let rect = Rect::from_min_size(
            area.left_top() + vec2(12.0, 64.0),
            vec2(212.0, (area.height() - 130.0).max(120.0)),
        );
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
        let frame = Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(12))
            .shadow(palette.lift_shadow())
            .stroke(Stroke::new(1.0, palette.separator))
            .inner_margin(Margin::same(10));
        let current_stroke = first
            .as_ref()
            .map(|e| e.stroke_color.clone())
            .unwrap_or(self.style.stroke_color.clone());
        let current_background = first
            .as_ref()
            .map(|e| e.background_color.clone())
            .unwrap_or(self.style.background_color.clone());
        let current_fill = first
            .as_ref()
            .map(|e| e.fill_style.clone())
            .unwrap_or(self.style.fill_style.clone());
        let current_width = first
            .as_ref()
            .map(|e| e.stroke_width)
            .unwrap_or(self.style.stroke_width);
        let current_stroke_style = first
            .as_ref()
            .map(|e| e.stroke_style.clone())
            .unwrap_or(self.style.stroke_style.clone());
        let current_roughness = first.as_ref().map(|e| e.roughness).unwrap_or(self.style.roughness);
        let mut opacity = first.as_ref().map(|e| e.opacity).unwrap_or(self.style.opacity);
        let text_element = selected.iter().find_map(|e| {
            if e.kind == "text" {
                Some(e.clone())
            } else {
                e.bound_text_id().and_then(|t| self.document.scene.find(&t).cloned())
            }
        });
        let current_font = text_element
            .as_ref()
            .and_then(|e| e.font_size)
            .unwrap_or(self.style.font_size);
        let current_align = text_element
            .as_ref()
            .and_then(|e| e.text_align.clone())
            .unwrap_or(self.style.text_align.clone());
        let current_family = text_element
            .as_ref()
            .and_then(|e| e.font_family)
            .unwrap_or(self.style.font_family);
        let arrow = selected.iter().find(|e| e.kind == "arrow").cloned();
        let current_start = arrow
            .as_ref()
            .map(|e| e.start_arrowhead.clone().flatten())
            .unwrap_or(self.style.start_arrowhead.clone());
        let current_end = arrow
            .as_ref()
            .map(|e| e.end_arrowhead.clone().flatten())
            .unwrap_or(self.style.end_arrowhead.clone());
        let sharp = first
            .as_ref()
            .map(|e| e.roundness.as_ref().is_none_or(|r| r.is_null()))
            .unwrap_or(self.style.sharp);
        enum Change {
            Stroke(String),
            Background(String),
            Fill(String),
            Width(f64),
            StrokeStyle(String),
            Roughness(f64),
            Opacity(f64),
            FontSize(f64),
            FontFamily(i64),
            Align(String),
            StartHead(Option<String>),
            EndHead(Option<String>),
            Sharp(bool),
            ArrowType(String),
            Order(bool, bool),
            Duplicate,
            Delete,
            Lock(bool),
        }
        let mut changes: Vec<Change> = Vec::new();
        frame.show(&mut child, |ui| {
            ui.set_width(rect.width() - 20.0);
            egui::ScrollArea::vertical()
                .max_height(rect.height() - 20.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    if !only_images {
                        widgets::section_title(ui, t("excalidraw.editor.stroke"));
                        ui.horizontal_wrapped(|ui| {
                            for color in [
                                "#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00", "#6741d9", "#868e96",
                            ] {
                                if swatch(ui, color, current_stroke.eq_ignore_ascii_case(color)).clicked() {
                                    changes.push(Change::Stroke(color.to_string()));
                                }
                            }
                        });
                    }
                    if has_shape {
                        widgets::section_title(ui, t("excalidraw.editor.background"));
                        ui.horizontal_wrapped(|ui| {
                            for color in [
                                "transparent",
                                "#ffc9c9",
                                "#b2f2bb",
                                "#a5d8ff",
                                "#ffec99",
                                "#d0bfff",
                                "#e9ecef",
                            ] {
                                if swatch(ui, color, current_background.eq_ignore_ascii_case(color)).clicked() {
                                    changes.push(Change::Background(color.to_string()));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.fill"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                ("hachure", t("excalidraw.editor.fill_hachure")),
                                ("cross-hatch", t("excalidraw.editor.fill_cross_hatch")),
                                ("solid", t("excalidraw.editor.fill_solid")),
                            ] {
                                if icon_choice(ui, Glyph::Fill(value), current_fill == value, label) {
                                    changes.push(Change::Fill(value.into()));
                                }
                            }
                        });
                    }
                    if !only_images && !(kinds.len() == 1 && kinds.contains("text")) {
                        widgets::section_title(ui, t("excalidraw.editor.stroke_width"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                (1.0, t("excalidraw.editor.width_thin")),
                                (2.0, t("excalidraw.editor.width_medium")),
                                (4.0, t("excalidraw.editor.width_bold")),
                            ] {
                                if icon_choice(ui, Glyph::Width(value), current_width == value, label) {
                                    changes.push(Change::Width(value));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.stroke_style"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                ("solid", t("excalidraw.editor.style_solid")),
                                ("dashed", t("excalidraw.editor.style_dashed")),
                                ("dotted", t("excalidraw.editor.style_dotted")),
                            ] {
                                if icon_choice(ui, Glyph::Style(value), current_stroke_style == value, label) {
                                    changes.push(Change::StrokeStyle(value.into()));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.sloppiness"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                (0.0, t("excalidraw.editor.sloppiness_architect")),
                                (1.0, t("excalidraw.editor.sloppiness_artist")),
                                (2.0, t("excalidraw.editor.sloppiness_cartoonist")),
                            ] {
                                if icon_choice(ui, Glyph::Rough(value), current_roughness == value, label) {
                                    changes.push(Change::Roughness(value));
                                }
                            }
                        });
                    }
                    if has_arrow || (creating && self.tool == Tool::Arrow) {
                        let current_type = first
                            .as_ref()
                            .filter(|e| e.kind == "arrow")
                            .map(|e| {
                                if e.elbowed == Some(true) {
                                    "elbow"
                                } else if e.roundness.as_ref().is_some_and(|r| !r.is_null()) {
                                    "round"
                                } else {
                                    "sharp"
                                }
                            })
                            .unwrap_or(self.style.arrow_type.as_str())
                            .to_string();
                        widgets::section_title(ui, t("excalidraw.editor.arrow_type"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                ("sharp", t("excalidraw.editor.arrow_sharp")),
                                ("round", t("excalidraw.editor.arrow_round")),
                                ("elbow", t("excalidraw.editor.arrow_elbow")),
                            ] {
                                if icon_choice(ui, Glyph::ArrowType(value), current_type == value, label) {
                                    changes.push(Change::ArrowType(value.into()));
                                }
                            }
                        });
                    }
                    if kinds
                        .iter()
                        .any(|k| matches!(k.as_str(), "rectangle" | "diamond" | "line"))
                    {
                        widgets::section_title(ui, t("excalidraw.editor.edges"));
                        ui.horizontal(|ui| {
                            if icon_choice(ui, Glyph::Corner(true), sharp, t("excalidraw.editor.edges_sharp")) {
                                changes.push(Change::Sharp(true));
                            }
                            if icon_choice(ui, Glyph::Corner(false), !sharp, t("excalidraw.editor.edges_round")) {
                                changes.push(Change::Sharp(false));
                            }
                        });
                    }
                    if has_arrow || (creating && self.tool == Tool::Arrow) {
                        let heads: [(Option<&str>, &str); 5] = [
                            (None, t("excalidraw.editor.head_none")),
                            (Some("arrow"), t("excalidraw.editor.head_arrow")),
                            (Some("triangle"), t("excalidraw.editor.head_triangle")),
                            (Some("bar"), t("excalidraw.editor.head_bar")),
                            (Some("dot"), t("excalidraw.editor.head_dot")),
                        ];
                        widgets::section_title(ui, t("excalidraw.editor.start_head"));
                        ui.horizontal_wrapped(|ui| {
                            for (value, label) in heads {
                                if icon_choice(ui, Glyph::Head(value, true), current_start.as_deref() == value, label) {
                                    changes.push(Change::StartHead(value.map(str::to_string)));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.end_head"));
                        ui.horizontal_wrapped(|ui| {
                            for (value, label) in heads {
                                if icon_choice(ui, Glyph::Head(value, false), current_end.as_deref() == value, label) {
                                    changes.push(Change::EndHead(value.map(str::to_string)));
                                }
                            }
                        });
                    }
                    if has_text || (creating && self.tool == Tool::Text) {
                        widgets::section_title(ui, t("excalidraw.editor.font"));
                        ui.horizontal(|ui| {
                            for (value, label) in [
                                (5, t("excalidraw.editor.font_hand")),
                                (6, t("excalidraw.editor.font_normal")),
                                (8, t("excalidraw.editor.font_code")),
                            ] {
                                let selected = match value {
                                    5 => matches!(current_family, 1 | 5),
                                    6 => matches!(current_family, 2 | 6 | 7),
                                    _ => matches!(current_family, 3 | 8),
                                };
                                if icon_choice(ui, Glyph::Font(value), selected, label) {
                                    changes.push(Change::FontFamily(value));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.font_size"));
                        ui.horizontal(|ui| {
                            for (value, label, tooltip) in [
                                (
                                    16.0,
                                    t("excalidraw.editor.size_small_short"),
                                    t("excalidraw.editor.size_small"),
                                ),
                                (
                                    20.0,
                                    t("excalidraw.editor.size_medium_short"),
                                    t("excalidraw.editor.size_medium"),
                                ),
                                (
                                    28.0,
                                    t("excalidraw.editor.size_large_short"),
                                    t("excalidraw.editor.size_large"),
                                ),
                                (
                                    36.0,
                                    t("excalidraw.editor.size_extra_large_short"),
                                    t("excalidraw.editor.size_extra_large"),
                                ),
                            ] {
                                if choice_button(ui, label, current_font == value, tooltip) {
                                    changes.push(Change::FontSize(value));
                                }
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.align"));
                        ui.horizontal(|ui| {
                            for (value, icon) in [
                                ("left", icons::TEXT_ALIGN_LEFT),
                                ("center", icons::TEXT_ALIGN_CENTER),
                                ("right", icons::TEXT_ALIGN_RIGHT),
                            ] {
                                let tooltip = match value {
                                    "left" => t("excalidraw.editor.align_left"),
                                    "center" => t("excalidraw.editor.align_center"),
                                    _ => t("excalidraw.editor.align_right"),
                                };
                                if choice_button(ui, icon, current_align == value, tooltip) {
                                    changes.push(Change::Align(value.into()));
                                }
                            }
                        });
                    }
                    widgets::section_title(ui, t("excalidraw.editor.opacity"));
                    let slider = ui.add(egui::Slider::new(&mut opacity, 0.0..=100.0).integer().show_value(true));
                    if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                        changes.push(Change::Opacity(opacity.round()));
                    }
                    if !selected.is_empty() {
                        widgets::section_title(ui, t("excalidraw.editor.layers"));
                        ui.horizontal(|ui| {
                            if choice_button(ui, icons::ARROW_LINE_DOWN, false, t("excalidraw.editor.send_to_back")) {
                                changes.push(Change::Order(false, false));
                            }
                            if choice_button(ui, icons::ARROW_DOWN, false, t("excalidraw.editor.send_backward")) {
                                changes.push(Change::Order(false, true));
                            }
                            if choice_button(ui, icons::ARROW_UP, false, t("excalidraw.editor.bring_forward")) {
                                changes.push(Change::Order(true, true));
                            }
                            if choice_button(ui, icons::ARROW_LINE_UP, false, t("excalidraw.editor.bring_to_front")) {
                                changes.push(Change::Order(true, false));
                            }
                        });
                        widgets::section_title(ui, t("excalidraw.editor.actions"));
                        ui.horizontal(|ui| {
                            if choice_button(ui, icons::COPY, false, t("excalidraw.editor.duplicate")) {
                                changes.push(Change::Duplicate);
                            }
                            let locked = selected.iter().all(|e| e.locked);
                            let lock_icon = if locked { icons::LOCK } else { icons::LOCK_OPEN };
                            if choice_button(
                                ui,
                                lock_icon,
                                locked,
                                if locked {
                                    t("excalidraw.editor.unlock")
                                } else {
                                    t("excalidraw.editor.lock")
                                },
                            ) {
                                changes.push(Change::Lock(!locked));
                            }
                            if choice_button(ui, icons::TRASH, false, t("excalidraw.editor.delete")) {
                                changes.push(Change::Delete);
                            }
                        });
                    }
                });
        });
        for change in changes {
            match change {
                Change::Stroke(c) => {
                    self.style.stroke_color = c.clone();
                    self.apply(true, |e| e.stroke_color = c.clone());
                }
                Change::Background(c) => {
                    self.style.background_color = c.clone();
                    self.apply(false, |e| {
                        if e.kind != "text" && e.kind != "image" {
                            e.background_color = c.clone()
                        }
                    });
                }
                Change::Fill(f) => {
                    self.style.fill_style = f.clone();
                    self.apply(false, |e| e.fill_style = f.clone());
                }
                Change::Width(w) => {
                    self.style.stroke_width = w;
                    self.apply(false, |e| e.stroke_width = w);
                }
                Change::StrokeStyle(s) => {
                    self.style.stroke_style = s.clone();
                    self.apply(false, |e| e.stroke_style = s.clone());
                }
                Change::Roughness(r) => {
                    self.style.roughness = r;
                    self.apply(false, |e| e.roughness = r);
                }
                Change::Opacity(o) => {
                    self.style.opacity = o;
                    self.apply(true, |e| e.opacity = o);
                }
                Change::FontSize(size) => {
                    self.style.font_size = size;
                    self.apply(true, |e| {
                        if e.kind == "text" {
                            e.font_size = Some(size);
                        }
                    });
                    self.relayout_text_selection(painter);
                }
                Change::FontFamily(family) => {
                    self.style.font_family = family;
                    self.apply(true, |e| {
                        if e.kind == "text" {
                            e.font_family = Some(family);
                        }
                    });
                    self.relayout_text_selection(painter);
                }
                Change::Align(a) => {
                    self.style.text_align = a.clone();
                    self.apply(true, |e| {
                        if e.kind == "text" {
                            e.text_align = Some(a.clone());
                        }
                    });
                    self.relayout_text_selection(painter);
                }
                Change::StartHead(h) => {
                    self.style.start_arrowhead = h.clone();
                    self.apply(false, |e| {
                        if e.kind == "arrow" {
                            e.start_arrowhead = Some(h.clone());
                        }
                    });
                }
                Change::EndHead(h) => {
                    self.style.end_arrowhead = h.clone();
                    self.apply(false, |e| {
                        if e.kind == "arrow" {
                            e.end_arrowhead = Some(h.clone());
                        }
                    });
                }
                Change::Sharp(s) => {
                    self.style.sharp = s;
                    self.apply(false, |e| {
                        e.roundness = match (s, e.kind.as_str()) {
                            (_, "arrow") => e.roundness.clone(),
                            (true, _) => None,
                            (false, "rectangle") => Some(serde_json::json!({ "type": 3 })),
                            (false, "diamond" | "line") => Some(serde_json::json!({ "type": 2 })),
                            (false, _) => e.roundness.clone(),
                        }
                    });
                }
                Change::ArrowType(kind) => {
                    self.style.arrow_type = kind.clone();
                    let arrows: Vec<String> = self
                        .selected_elements()
                        .iter()
                        .filter(|e| e.kind == "arrow")
                        .map(|e| e.id.clone())
                        .collect();
                    if !arrows.is_empty() {
                        self.snapshot();
                    }
                    for id in &arrows {
                        let was_elbow = self.document.scene.find(id).is_some_and(|e| e.elbowed == Some(true));
                        if let Some(e) = self.document.scene.find_mut(id) {
                            e.elbowed = Some(kind == "elbow");
                            e.roundness = (kind == "round").then(|| serde_json::json!({ "type": 2 }));
                            if was_elbow
                                && kind != "elbow"
                                && let Some(points) = e.points.as_mut()
                                && points.len() > 2
                            {
                                let (first, last) = (points[0], points[points.len() - 1]);
                                *points = vec![first, last];
                            }
                            e.normalize_points();
                        }
                        if kind == "elbow" {
                            self.reroute(id);
                        }
                    }
                    if !arrows.is_empty() {
                        self.finish_change(&arrows);
                    }
                }
                Change::Order(front, step) => self.reorder(front, step),
                Change::Duplicate => self.duplicate(),
                Change::Delete => self.delete_selection(),
                Change::Lock(lock) => self.apply(false, |e| e.locked = lock),
            }
        }
    }

    fn relayout_text_selection(&mut self, painter: &Painter) {
        let selected: Vec<Element> = self.collect_with_bound_text(&self.selection.clone());
        for element in selected {
            if element.kind != "text" {
                continue;
            }
            match element.container() {
                Some(container) => {
                    let container = container.to_string();
                    self.layout_bound_text(&container, painter);
                }
                None => {
                    let text = element
                        .original_text
                        .clone()
                        .or(element.text.clone())
                        .unwrap_or_default();
                    let font_size = element.font_size.unwrap_or(20.0);
                    let line_height = element.line_height.unwrap_or(1.25);
                    if element.auto_resize == Some(false) && element.width > 0.0 {
                        let wrapped = wrap_text(painter, &text, font_size, element.font_family, element.width);
                        let (_, h) =
                            render::measure_text(painter, &wrapped, font_size, element.font_family, line_height);
                        if let Some(e) = self.document.scene.find_mut(&element.id) {
                            e.text = Some(wrapped);
                            e.height = h;
                        }
                    } else {
                        let (w, h) = render::measure_text(painter, &text, font_size, element.font_family, line_height);
                        if let Some(e) = self.document.scene.find_mut(&element.id) {
                            e.width = w;
                            e.height = h;
                        }
                    }
                }
            }
        }
    }

    fn zoom_controls(&mut self, ui: &mut Ui, area: Rect) {
        let palette = theme::Palette::of(ui.ctx());
        let rect = Rect::from_min_size(area.left_bottom() + vec2(12.0, -50.0), vec2(290.0, 38.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let frame = Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(10))
            .shadow(palette.card_shadow())
            .stroke(Stroke::new(1.0, palette.separator))
            .inner_margin(Margin::symmetric(6, 4));
        frame.show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets::icon_button(ui, icons::MAGNIFYING_GLASS_MINUS, t("excalidraw.editor.zoom_out")).clicked() {
                self.zoom_at(1.0 / 1.2, self.viewport.center());
            }
            let label = format!("{:.0}%", self.camera.zoom * 100.0);
            if ui
                .add(
                    egui::Label::new(RichText::new(label).font(theme::mono(12.0)).color(palette.text))
                        .sense(Sense::click()),
                )
                .on_hover_text(t("excalidraw.editor.zoom_reset"))
                .clicked()
            {
                self.zoom_at(1.0 / self.camera.zoom, self.viewport.center());
            }
            if widgets::icon_button(ui, icons::MAGNIFYING_GLASS_PLUS, t("excalidraw.editor.zoom_in")).clicked() {
                self.zoom_at(1.2, self.viewport.center());
            }
            if widgets::icon_button(ui, icons::CORNERS_OUT, t("excalidraw.editor.zoom_fit")).clicked() {
                self.fit();
            }
            let (sep, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
            ui.painter()
                .vline(sep.center().x, sep.y_range(), Stroke::new(1.0, palette.separator));
            if widgets::icon_button(ui, icons::ARROW_U_UP_LEFT, t("excalidraw.editor.undo")).clicked() {
                self.undo();
            }
            if widgets::icon_button(ui, icons::ARROW_U_UP_RIGHT, t("excalidraw.editor.redo")).clicked() {
                self.redo();
            }
        });
    }

    fn image_picker(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.files.is_empty() {
            picker.files = host
                .files()
                .into_iter()
                .filter(|p| {
                    p.extension()
                        .map(|e| e.to_string_lossy().to_lowercase())
                        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
                })
                .collect();
            picker.files.sort();
        }
        let palette = theme::Palette::of(ui.ctx());
        let mut chosen: Option<PathBuf> = None;
        let mut close = false;
        let modal = egui::Modal::new(Id::unique(("excalidraw-image-picker", &self.path))).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            ui.label(
                RichText::new(t("excalidraw.editor.insert_image_title"))
                    .font(theme::bold(17.0))
                    .color(palette.text),
            );
            ui.add_space(6.0);
            let picker = self.picker.as_mut().expect("picker");
            let field = widgets::search_field(
                ui,
                "excalidraw-image-search",
                &mut picker.query,
                t("excalidraw.editor.search_image"),
                460.0,
            );
            field.request_focus();
            ui.add_space(6.0);
            let query = picker.query.to_lowercase();
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                let matches: Vec<&PathBuf> = picker
                    .files
                    .iter()
                    .filter(|p| query.is_empty() || p.to_string_lossy().to_lowercase().contains(&query))
                    .take(300)
                    .collect();
                if matches.is_empty() {
                    widgets::empty_state(
                        ui,
                        icons::IMAGE,
                        t("excalidraw.editor.no_images"),
                        t("excalidraw.editor.no_images_hint"),
                    );
                }
                for path in matches {
                    if widgets::menu_item(ui, icons::FILE_IMAGE, &path.to_string_lossy(), false) {
                        chosen = Some(path.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::Button::new(t("excalidraw.editor.cancel")).show(ui).clicked() {
                    close = true;
                }
            });
        });
        if modal.should_close() {
            close = true;
        }
        if let Some(path) = chosen {
            self.picker = None;
            self.insert_image(&path, host);
        } else if close {
            self.picker = None;
            self.tool = Tool::Selection;
        }
    }
}

fn hit_element_area(element: &Element, x: f64, y: f64, tolerance: f64) -> bool {
    let (cx, cy) = element.center();
    let (lx, ly) = rotate(x, y, cx, cy, -element.angle);
    let (x1, y1, x2, y2) = element.local_bounds();
    lx >= x1 - tolerance && lx <= x2 + tolerance && ly >= y1 - tolerance && ly <= y2 + tolerance
}

impl FileView for Editor {
    fn ui(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        self.poll_load();
        let palette = theme::Palette::of(ui.ctx());
        let area = ui.available_rect_before_wrap();
        match &self.load {
            LoadState::Loading(_) => {
                ui.allocate_rect(area, Sense::hover());
                ui.painter().text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    t("excalidraw.loading"),
                    theme::medium(14.0),
                    palette.text_secondary,
                );
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                return;
            }
            LoadState::Failed(err) => {
                let err = err.clone();
                let mut retry = false;
                ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                    widgets::empty_state(ui, icons::WARNING, t("excalidraw.editor.open_failed"), &err);
                    ui.vertical_centered(|ui| {
                        if widgets::Button::new(t("excalidraw.editor.retry")).show(ui).clicked() {
                            retry = true;
                        }
                    });
                });
                if retry {
                    self.reload(host);
                }
                return;
            }
            LoadState::Ready => {}
        }
        self.viewport = area;
        let ctx = ui.ctx().clone();
        self.images.poll(&ctx);
        if self.needs_fit && area.width() > 10.0 {
            self.fit();
            self.needs_fit = false;
        }
        ui.allocate_rect(area, Sense::hover());
        let response = ui.interact(
            area,
            Id::unique(("excalidraw-canvas", &self.path)),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(area);
        let dark = self.effective_dark(host);
        painter.rect_filled(area, 0, render::canvas_background(&self.document.scene, dark));
        let focused = ctx.memory(|m| match m.focused() {
            Some(id) => id == response.id,
            None => response.hovered(),
        });
        if self.editing.is_none() && focused {
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S))
                && let Err(err) = self.save(host)
            {
                host.error(&err);
            }
            let (images, files) = ui.input(|i| {
                let images: Vec<std::sync::Arc<sooth_api::egui::ColorImage>> = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        Event::PasteImage(image) => Some(image.clone()),
                        _ => None,
                    })
                    .collect();
                let files: Vec<PathBuf> = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        Event::Paste(text) => Some(image_paths_in(text)),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                (images, files)
            });
            if !images.is_empty() || !files.is_empty() {
                self.image_drop = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p));
            }
            for image in images {
                self.paste_image(&image, host);
            }
            if !files.is_empty() {
                self.import_image_files(&files, host);
            }
            self.handle_keys(ui, &painter);
        }
        let dropped: Vec<PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !image_paths_in(&p.to_string_lossy()).is_empty())
                .collect()
        });
        if !dropped.is_empty() && response.hovered() {
            self.image_drop = ui.input(|i| i.pointer.hover_pos());
            self.import_image_files(&dropped, host);
        }
        if self.editing.is_none() {
            self.pointer(ui, &response, &painter);
            self.context_menu(&response);
        }
        if !self.pending_wrap.is_empty() && matches!(self.drag, Drag::Resize { .. }) {
            for id in self.pending_wrap.clone() {
                let Some(element) = self.document.scene.find(&id).cloned() else {
                    continue;
                };
                let text = element
                    .original_text
                    .clone()
                    .or(element.text.clone())
                    .unwrap_or_default();
                let font_size = element.font_size.unwrap_or(20.0);
                let wrapped = wrap_text(&painter, &text, font_size, element.font_family, element.width);
                let (_, height) = render::measure_text(
                    &painter,
                    &wrapped,
                    font_size,
                    element.font_family,
                    element.line_height.unwrap_or(1.25),
                );
                if let Some(e) = self.document.scene.find_mut(&id) {
                    e.text = Some(wrapped);
                    e.height = height;
                }
            }
        }
        if !self.drag_is_resize() {
            self.pending_wrap.clear();
        }
        if !self.pending_layout.is_empty() && matches!(self.drag, Drag::Resize { .. }) {
            let containers = self.pending_layout.clone();
            for container in containers {
                self.layout_bound_text(&container, &painter);
            }
        }
        self.place_arrow_labels();
        let hidden: HashSet<String> = self.editing.as_ref().map(|e| e.id.clone()).into_iter().collect();
        let render_ctx = RenderContext {
            camera: self.camera,
            dark,
            clip: area,
            hidden,
        };
        {
            let mut resolver = Resolver {
                store: &mut self.images,
                document: &self.document,
                drawing: &self.path,
                host: &*host,
                ctx: &ctx,
            };
            render::draw_scene(&painter, &self.document.scene, &render_ctx, &mut resolver);
        }
        self.sync_proposal(host);
        if let Some(view) = self.proposal.as_ref().filter(|_| !self.proposal_hidden) {
            let mut resolver = Resolver {
                store: &mut self.images,
                document: &view.document,
                drawing: &self.path,
                host: &*host,
                ctx: &ctx,
            };
            draw_proposal(&painter, view, &self.document, &render_ctx, &mut resolver);
        }
        self.draw_overlay(&painter);
        self.draw_guides(&painter);
        let (hover, modifiers) = ui.input(|i| (i.pointer.hover_pos(), i.modifiers));
        self.draw_anchors(&painter, hover.filter(|p| area.contains(*p)), modifiers);
        self.text_overlay(ui, &painter, dark);
        self.toolbar(ui, area, host);
        self.properties(ui, area, &painter);
        self.proposal_bar(ui, area, host);
        self.zoom_controls(ui, area);
        if let Some(err) = &self.error {
            let pos = area.right_bottom() - vec2(12.0, 20.0);
            painter.text(pos, Align2::RIGHT_CENTER, err, theme::medium(12.0), palette.red);
        }
        self.image_picker(ui, host);
        self.autosave(host);
        if self.dirty {
            ctx.request_repaint_after(Duration::from_millis(300));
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
        if !matches!(self.load, LoadState::Ready) {
            return Ok(());
        }
        self.style.write_app_state(&mut self.document.scene.app_state);
        let content = self.document.serialize(self.config.compress);
        host.write(&self.path, content.as_bytes())
            .map_err(|e| tf("excalidraw.editor.save_failed", &[("error", &e)]))?;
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
    }
}

fn draw_proposal(
    painter: &Painter,
    view: &crate::review::ProposalView,
    current: &Document,
    ctx: &RenderContext,
    textures: &mut dyn render::Textures,
) {
    let added = Color32::from_rgb(0x2f, 0x9e, 0x44);
    let changed = Color32::from_rgb(0xe8, 0x8a, 0x00);
    let removed = Color32::from_rgb(0xe0, 0x31, 0x31);
    for id in &view.removed {
        if let Some(element) = current.scene.find(id) {
            let (x1, y1, x2, y2) = element.rotated_bounds();
            let rect = Rect::from_two_pos(ctx.camera.to_screen(x1, y1), ctx.camera.to_screen(x2, y2)).expand(6.0);
            painter.rect_filled(rect, 6, removed.gamma_multiply(0.12));
            painter.rect_stroke(rect, 6, Stroke::new(1.5, removed), StrokeKind::Outside);
            painter.line_segment(
                [rect.left_top(), rect.right_bottom()],
                Stroke::new(1.0, removed.gamma_multiply(0.6)),
            );
        }
    }
    for mut ghost in view.ghosts() {
        ghost.opacity = (ghost.opacity * 0.7).max(35.0);
        render::draw_element(painter, &ghost, &view.document.scene, ctx, textures);
    }
    for (ids, color) in [(&view.added, added), (&view.changed, changed)] {
        for id in ids {
            if let Some(element) = view.document.scene.find(id) {
                let (x1, y1, x2, y2) = element.rotated_bounds();
                let rect = Rect::from_two_pos(ctx.camera.to_screen(x1, y1), ctx.camera.to_screen(x2, y2)).expand(6.0);
                painter.rect_filled(rect, 6, color.gamma_multiply(0.07));
                let dashes = egui::Shape::dashed_line(
                    &[
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ],
                    Stroke::new(1.5, color),
                    6.0,
                    4.0,
                );
                painter.extend(dashes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_steps_move_containers_with_their_text_and_groups() {
        let mut random = Random::new();
        let style = Style::default();
        let element = |id: &str, container: Option<&str>, group: Option<&str>, random: &mut Random| {
            let mut e = new_element("rectangle", 0.0, 0.0, &style, random);
            e.id = id.to_string();
            e.container_id = container.map(|c| Some(c.to_string()));
            e.group_ids = group.map(|g| vec![g.to_string()]).unwrap_or_default();
            e
        };
        let elements = vec![
            element("blue", None, None, &mut random),
            element("blue-text", Some("blue"), None, &mut random),
            element("yellow", None, None, &mut random),
            element("yellow-text", Some("yellow"), None, &mut random),
            element("g1", None, Some("g"), &mut random),
            element("g2", None, Some("g"), &mut random),
        ];
        let units = layer_units(elements);
        let ids: Vec<Vec<&str>> = units
            .iter()
            .map(|u| u.iter().map(|e| e.id.as_str()).collect())
            .collect();
        assert_eq!(
            ids,
            vec![
                vec!["blue", "blue-text"],
                vec!["yellow", "yellow-text"],
                vec!["g1", "g2"]
            ]
        );
        assert_eq!(step_order(&[false, true, false], false), vec![1, 0, 2]);
        assert_eq!(step_order(&[false, true, false], true), vec![0, 2, 1]);
        assert_eq!(step_order(&[true, true, false], true), vec![2, 0, 1]);
        assert_eq!(step_order(&[true, false, false], false), vec![0, 1, 2]);
    }

    #[test]
    fn names_pasted_images_like_obsidian() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 8, 13, 10, 5, 22).unwrap() + chrono::Duration::milliseconds(903);
        assert_eq!(pasted_image_name(now), "Pasted Image 20260813100522_903.png");
    }

    #[test]
    fn finds_image_paths_in_pasted_text() {
        let dir = std::env::temp_dir().join(format!("sooth-paste-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("foto 1.png");
        std::fs::write(&file, b"x").unwrap();
        let uri = format!("file://{}", file.to_string_lossy().replace(' ', "%20"));
        assert_eq!(image_paths_in(&uri), vec![file.clone()]);
        assert!(image_paths_in("texto qualquer").is_empty());
        assert!(image_paths_in(&dir.join("nao-existe.png").to_string_lossy()).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn anchors_sit_on_side_midpoints() {
        let mut random = Random::new();
        let mut element = new_element("rectangle", 10.0, 20.0, &Style::default(), &mut random);
        element.width = 100.0;
        element.height = 40.0;
        assert_eq!(
            anchors_of(&element),
            [(60.0, 20.0), (110.0, 40.0), (60.0, 60.0), (10.0, 40.0)]
        );
    }
}
