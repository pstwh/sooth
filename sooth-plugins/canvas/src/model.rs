use serde::Serialize;
use serde_json::{Map, Value};
use sooth_api::egui::{Color32, Pos2, Rect, Vec2, pos2, vec2};

use crate::i18n::{t, tf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

    pub fn parse(value: &str) -> Option<Side> {
        match value {
            "top" => Some(Side::Top),
            "right" => Some(Side::Right),
            "bottom" => Some(Side::Bottom),
            "left" => Some(Side::Left),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    pub fn normal(self) -> Vec2 {
        match self {
            Side::Top => vec2(0.0, -1.0),
            Side::Right => vec2(1.0, 0.0),
            Side::Bottom => vec2(0.0, 1.0),
            Side::Left => vec2(-1.0, 0.0),
        }
    }

    pub fn anchor(self, rect: Rect) -> Pos2 {
        match self {
            Side::Top => rect.center_top(),
            Side::Right => rect.right_center(),
            Side::Bottom => rect.center_bottom(),
            Side::Left => rect.left_center(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    Text,
    File,
    Link,
    Group,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub map: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub map: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Canvas {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub extra: Map<String, Value>,
}

fn string(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

fn number(map: &Map<String, Value>, key: &str) -> f32 {
    map.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32
}

fn set_string(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    match value {
        Some(value) => {
            map.insert(key.to_string(), Value::String(value.to_string()));
        }
        None => {
            map.shift_remove(key);
        }
    }
}

fn integer(value: f32) -> Value {
    Value::from(value.round() as i64)
}

impl Node {
    pub fn id(&self) -> String {
        string(&self.map, "id").unwrap_or_default()
    }

    pub fn kind(&self) -> NodeKind {
        match self.map.get("type").and_then(Value::as_str) {
            Some("text") => NodeKind::Text,
            Some("file") => NodeKind::File,
            Some("link") => NodeKind::Link,
            Some("group") => NodeKind::Group,
            _ => NodeKind::Other,
        }
    }

    pub fn rect(&self) -> Rect {
        Rect::from_min_size(
            pos2(number(&self.map, "x"), number(&self.map, "y")),
            vec2(
                number(&self.map, "width").max(1.0),
                number(&self.map, "height").max(1.0),
            ),
        )
    }

    pub fn set_rect(&mut self, rect: Rect) {
        self.map.insert("x".into(), integer(rect.min.x));
        self.map.insert("y".into(), integer(rect.min.y));
        self.map.insert("width".into(), integer(rect.width().max(20.0)));
        self.map.insert("height".into(), integer(rect.height().max(20.0)));
    }

    pub fn translate(&mut self, delta: Vec2) {
        let rect = self.rect().translate(delta);
        self.map.insert("x".into(), integer(rect.min.x));
        self.map.insert("y".into(), integer(rect.min.y));
    }

    pub fn text(&self) -> String {
        string(&self.map, "text").unwrap_or_default()
    }

    pub fn set_text(&mut self, text: &str) {
        self.map.insert("text".into(), Value::String(text.to_string()));
    }

    pub fn file(&self) -> Option<String> {
        string(&self.map, "file")
    }

    pub fn subpath(&self) -> Option<String> {
        string(&self.map, "subpath").filter(|s| !s.is_empty())
    }

    pub fn url(&self) -> Option<String> {
        string(&self.map, "url")
    }

    pub fn label(&self) -> Option<String> {
        string(&self.map, "label")
    }

    pub fn set_label(&mut self, label: &str) {
        set_string(&mut self.map, "label", Some(label));
    }

    pub fn background(&self) -> Option<String> {
        string(&self.map, "background")
    }

    pub fn color(&self) -> Option<String> {
        string(&self.map, "color").filter(|c| !c.is_empty())
    }

    pub fn set_color(&mut self, color: Option<&str>) {
        set_string(&mut self.map, "color", color);
    }

    pub fn set_id(&mut self, id: &str) {
        self.map.insert("id".into(), Value::String(id.to_string()));
    }

    fn base(id: &str, kind: &str) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("id".into(), Value::String(id.to_string()));
        map.insert("type".into(), Value::String(kind.to_string()));
        map
    }

    fn finish(mut map: Map<String, Value>, rect: Rect) -> Node {
        map.insert("x".into(), integer(rect.min.x));
        map.insert("y".into(), integer(rect.min.y));
        map.insert("width".into(), integer(rect.width()));
        map.insert("height".into(), integer(rect.height()));
        Node { map }
    }

    pub fn new_text(id: &str, text: &str, rect: Rect) -> Node {
        let mut map = Self::base(id, "text");
        map.insert("text".into(), Value::String(text.to_string()));
        Self::finish(map, rect)
    }

    pub fn new_file(id: &str, file: &str, rect: Rect) -> Node {
        let mut map = Self::base(id, "file");
        map.insert("file".into(), Value::String(file.to_string()));
        Self::finish(map, rect)
    }

    pub fn new_link(id: &str, url: &str, rect: Rect) -> Node {
        let mut map = Self::base(id, "link");
        map.insert("url".into(), Value::String(url.to_string()));
        Self::finish(map, rect)
    }

    pub fn new_group(id: &str, label: &str, rect: Rect) -> Node {
        let map = Self::base(id, "group");
        let mut node = Self::finish(map, rect);
        if !label.is_empty() {
            node.set_label(label);
        }
        node
    }
}

impl Edge {
    pub fn id(&self) -> String {
        string(&self.map, "id").unwrap_or_default()
    }

    pub fn from_node(&self) -> String {
        string(&self.map, "fromNode").unwrap_or_default()
    }

    pub fn to_node(&self) -> String {
        string(&self.map, "toNode").unwrap_or_default()
    }

    pub fn from_side(&self) -> Option<Side> {
        self.map.get("fromSide").and_then(Value::as_str).and_then(Side::parse)
    }

    pub fn to_side(&self) -> Option<Side> {
        self.map.get("toSide").and_then(Value::as_str).and_then(Side::parse)
    }

    pub fn from_arrow(&self) -> bool {
        self.map.get("fromEnd").and_then(Value::as_str) == Some("arrow")
    }

    pub fn to_arrow(&self) -> bool {
        self.map.get("toEnd").and_then(Value::as_str) != Some("none")
    }

    pub fn color(&self) -> Option<String> {
        string(&self.map, "color").filter(|c| !c.is_empty())
    }

    pub fn set_color(&mut self, color: Option<&str>) {
        set_string(&mut self.map, "color", color);
    }

    pub fn label(&self) -> Option<String> {
        string(&self.map, "label").filter(|l| !l.is_empty())
    }

    pub fn set_label(&mut self, label: &str) {
        set_string(&mut self.map, "label", (!label.is_empty()).then_some(label));
    }

    pub fn set_id(&mut self, id: &str) {
        self.map.insert("id".into(), Value::String(id.to_string()));
    }

    pub fn rename_endpoints(&mut self, from: &str, to: &str) {
        self.map.insert("fromNode".into(), Value::String(from.to_string()));
        self.map.insert("toNode".into(), Value::String(to.to_string()));
    }

    pub fn new(id: &str, from: &str, from_side: Side, to: &str, to_side: Side) -> Edge {
        let mut map = Map::new();
        map.insert("id".into(), Value::String(id.to_string()));
        map.insert("fromNode".into(), Value::String(from.to_string()));
        map.insert("fromSide".into(), Value::String(from_side.as_str().into()));
        map.insert("toNode".into(), Value::String(to.to_string()));
        map.insert("toSide".into(), Value::String(to_side.as_str().into()));
        Edge { map }
    }
}

impl Canvas {
    pub fn parse(text: &str) -> Result<Canvas, String> {
        if text.trim().is_empty() {
            return Ok(Canvas::default());
        }
        let value: Value = serde_json::from_str(text).map_err(|e| tf("canvas.model.invalid", &[("error", &e)]))?;
        let Value::Object(mut root) = value else {
            return Err(t("canvas.model.not_an_object").into());
        };
        let take = |root: &mut Map<String, Value>, key: &str| -> Vec<Map<String, Value>> {
            match root.shift_remove(key) {
                Some(Value::Array(items)) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Object(map) => Some(map),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            }
        };
        let nodes = take(&mut root, "nodes").into_iter().map(|map| Node { map }).collect();
        let edges = take(&mut root, "edges").into_iter().map(|map| Edge { map }).collect();
        Ok(Canvas {
            nodes,
            edges,
            extra: root,
        })
    }

    pub fn to_value(&self) -> Value {
        let mut root = Map::new();
        root.insert(
            "nodes".into(),
            Value::Array(self.nodes.iter().map(|n| Value::Object(n.map.clone())).collect()),
        );
        root.insert(
            "edges".into(),
            Value::Array(self.edges.iter().map(|e| Value::Object(e.map.clone())).collect()),
        );
        for (key, value) in &self.extra {
            root.insert(key.clone(), value.clone());
        }
        Value::Object(root)
    }

    pub fn serialize(&self) -> String {
        let mut out = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
        if self.to_value().serialize(&mut serializer).is_err() {
            return String::from("{\"nodes\":[],\"edges\":[]}");
        }
        String::from_utf8(out).unwrap_or_default()
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id() == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id() == id)
    }

    pub fn edge_mut(&mut self, id: &str) -> Option<&mut Edge> {
        self.edges.iter_mut().find(|e| e.id() == id)
    }

    pub fn bounds(&self) -> Option<Rect> {
        self.nodes.iter().map(Node::rect).reduce(|a, b| a.union(b))
    }

    pub fn remove_nodes(&mut self, ids: &[String]) {
        self.nodes.retain(|n| !ids.contains(&n.id()));
        self.edges
            .retain(|e| !ids.contains(&e.from_node()) && !ids.contains(&e.to_node()));
    }

    pub fn contained_in(&self, group: &str) -> Vec<String> {
        let Some(outer) = self.node(group).map(Node::rect) else {
            return Vec::new();
        };
        self.nodes
            .iter()
            .filter(|n| n.id() != group && outer.contains_rect(n.rect()))
            .map(Node::id)
            .collect()
    }

    pub fn edge_endpoints(&self, edge: &Edge) -> Option<(Pos2, Side, Pos2, Side)> {
        let from = self.node(&edge.from_node())?.rect();
        let to = self.node(&edge.to_node())?.rect();
        let (auto_from, auto_to) = auto_sides(from, to);
        let from_side = edge.from_side().unwrap_or(auto_from);
        let to_side = edge.to_side().unwrap_or(auto_to);
        Some((from_side.anchor(from), from_side, to_side.anchor(to), to_side))
    }
}

pub fn auto_sides(from: Rect, to: Rect) -> (Side, Side) {
    let delta = to.center() - from.center();
    if delta.x.abs() >= delta.y.abs() {
        if delta.x >= 0.0 {
            (Side::Right, Side::Left)
        } else {
            (Side::Left, Side::Right)
        }
    } else if delta.y >= 0.0 {
        (Side::Bottom, Side::Top)
    } else {
        (Side::Top, Side::Bottom)
    }
}

pub fn nearest_side(rect: Rect, point: Pos2) -> Side {
    Side::ALL
        .into_iter()
        .min_by(|a, b| {
            a.anchor(rect)
                .distance_sq(point)
                .total_cmp(&b.anchor(rect).distance_sq(point))
        })
        .unwrap_or(Side::Left)
}

pub fn bezier(from: Pos2, from_side: Side, to: Pos2, to_side: Side) -> [Pos2; 4] {
    let distance = from.distance(to);
    let strength = (distance * 0.5).clamp(40.0, 260.0);
    [
        from,
        from + from_side.normal() * strength,
        to + to_side.normal() * strength,
        to,
    ]
}

pub fn bezier_point(points: &[Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let a = points[0].to_vec2() * (u * u * u);
    let b = points[1].to_vec2() * (3.0 * u * u * t);
    let c = points[2].to_vec2() * (3.0 * u * t * t);
    let d = points[3].to_vec2() * (t * t * t);
    (a + b + c + d).to_pos2()
}

pub fn distance_to_bezier(points: &[Pos2; 4], point: Pos2) -> f32 {
    let mut best = f32::MAX;
    let mut previous = points[0];
    for step in 1..=32 {
        let current = bezier_point(points, step as f32 / 32.0);
        let segment = current - previous;
        let length_sq = segment.length_sq().max(1e-6);
        let t = ((point - previous).dot(segment) / length_sq).clamp(0.0, 1.0);
        best = best.min((previous + segment * t).distance(point));
        previous = current;
    }
    best
}

pub const PRESETS: [(&str, u32); 6] = [
    ("1", 0xFB464C),
    ("2", 0xE9973F),
    ("3", 0xE0DE71),
    ("4", 0x44CF6E),
    ("5", 0x53DFDD),
    ("6", 0xA882FF),
];

pub fn color_of(value: &str) -> Option<Color32> {
    if let Some((_, hex)) = PRESETS.iter().find(|(key, _)| *key == value) {
        return Some(Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, *hex as u8));
    }
    let hex = value.strip_prefix('#')?;
    let expanded: String = if hex.len() == 3 {
        hex.chars().flat_map(|c| [c, c]).collect()
    } else {
        hex.to_string()
    };
    if expanded.len() != 6 {
        return None;
    }
    let raw = u32::from_str_radix(&expanded, 16).ok()?;
    Some(Color32::from_rgb((raw >> 16) as u8, (raw >> 8) as u8, raw as u8))
}

pub fn new_id(seed: u64) -> String {
    let mut state = seed
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let mut out = String::with_capacity(16);
    for _ in 0..16 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push(char::from_digit((state % 16) as u32, 16).unwrap_or('0'));
    }
    out
}

pub fn empty_document() -> String {
    Canvas::default().serialize()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "{\n\t\"nodes\": [\n\t\t{\n\t\t\t\"id\": \"a1b2c3d4e5f60718\",\n\t\t\t\"type\": \"group\",\n\t\t\t\"x\": -400,\n\t\t\t\"y\": -300,\n\t\t\t\"width\": 900,\n\t\t\t\"height\": 600,\n\t\t\t\"label\": \"Projeto\"\n\t\t},\n\t\t{\n\t\t\t\"id\": \"0011223344556677\",\n\t\t\t\"type\": \"text\",\n\t\t\t\"text\": \"# Ideia\\nTexto **forte**\",\n\t\t\t\"x\": -360,\n\t\t\t\"y\": -240,\n\t\t\t\"width\": 250,\n\t\t\t\"height\": 120,\n\t\t\t\"color\": \"1\"\n\t\t},\n\t\t{\n\t\t\t\"id\": \"8899aabbccddeeff\",\n\t\t\t\"type\": \"file\",\n\t\t\t\"file\": \"Notas/Arquitetura.md\",\n\t\t\t\"subpath\": \"#Plugins\",\n\t\t\t\"x\": 0,\n\t\t\t\"y\": -240,\n\t\t\t\"width\": 400,\n\t\t\t\"height\": 400,\n\t\t\t\"color\": \"#ff8800\",\n\t\t\t\"styleAttributes\": {}\n\t\t},\n\t\t{\n\t\t\t\"id\": \"fedcba9876543210\",\n\t\t\t\"type\": \"link\",\n\t\t\t\"url\": \"https://obsidian.md\",\n\t\t\t\"x\": -360,\n\t\t\t\"y\": 60,\n\t\t\t\"width\": 300,\n\t\t\t\"height\": 200\n\t\t}\n\t],\n\t\"edges\": [\n\t\t{\n\t\t\t\"id\": \"e1e1e1e1e1e1e1e1\",\n\t\t\t\"fromNode\": \"0011223344556677\",\n\t\t\t\"fromSide\": \"right\",\n\t\t\t\"toNode\": \"8899aabbccddeeff\",\n\t\t\t\"toSide\": \"left\",\n\t\t\t\"label\": \"usa\"\n\t\t},\n\t\t{\n\t\t\t\"id\": \"e2e2e2e2e2e2e2e2\",\n\t\t\t\"fromNode\": \"0011223344556677\",\n\t\t\t\"fromSide\": \"bottom\",\n\t\t\t\"fromEnd\": \"arrow\",\n\t\t\t\"toNode\": \"fedcba9876543210\",\n\t\t\t\"toSide\": \"top\",\n\t\t\t\"toEnd\": \"none\",\n\t\t\t\"color\": \"5\"\n\t\t}\n\t],\n\t\"metadata\": {\n\t\t\"version\": \"1.0-1.0\"\n\t}\n}";

    #[test]
    fn roundtrip_is_byte_identical() {
        let canvas = Canvas::parse(SAMPLE).unwrap();
        assert_eq!(canvas.nodes.len(), 4);
        assert_eq!(canvas.edges.len(), 2);
        assert_eq!(canvas.serialize(), SAMPLE);
    }

    #[test]
    fn reads_node_kinds_and_fields() {
        let canvas = Canvas::parse(SAMPLE).unwrap();
        let kinds: Vec<NodeKind> = canvas.nodes.iter().map(Node::kind).collect();
        assert_eq!(
            kinds,
            vec![NodeKind::Group, NodeKind::Text, NodeKind::File, NodeKind::Link]
        );
        assert_eq!(canvas.nodes[0].label().as_deref(), Some("Projeto"));
        assert_eq!(canvas.nodes[2].subpath().as_deref(), Some("#Plugins"));
        assert_eq!(canvas.nodes[3].url().as_deref(), Some("https://obsidian.md"));
        assert_eq!(
            canvas.nodes[1].rect(),
            Rect::from_min_size(pos2(-360.0, -240.0), vec2(250.0, 120.0))
        );
        assert!(canvas.edges[0].to_arrow());
        assert!(!canvas.edges[0].from_arrow());
        assert!(canvas.edges[1].from_arrow());
        assert!(!canvas.edges[1].to_arrow());
        assert_eq!(canvas.contained_in("a1b2c3d4e5f60718").len(), 3);
    }

    #[test]
    fn edits_keep_unknown_fields_and_integers() {
        let mut canvas = Canvas::parse(SAMPLE).unwrap();
        let node = canvas.node_mut("8899aabbccddeeff").unwrap();
        node.translate(vec2(10.4, -5.6));
        node.set_color(Some("3"));
        let text = canvas.serialize();
        assert!(text.contains("\"x\": 10,"));
        assert!(text.contains("\"y\": -246,"));
        assert!(text.contains("\"styleAttributes\": {}"));
        assert!(text.contains("\"metadata\""));
        let reparsed = Canvas::parse(&text).unwrap();
        assert_eq!(reparsed.nodes[2].color().as_deref(), Some("3"));
    }

    #[test]
    fn color_mapping() {
        assert_eq!(color_of("1"), Some(Color32::from_rgb(0xFB, 0x46, 0x4C)));
        assert_eq!(color_of("6"), Some(Color32::from_rgb(0xA8, 0x82, 0xFF)));
        assert_eq!(color_of("#ff8800"), Some(Color32::from_rgb(0xFF, 0x88, 0x00)));
        assert_eq!(color_of("#f80"), Some(Color32::from_rgb(0xFF, 0x88, 0x00)));
        assert_eq!(color_of("9"), None);
    }

    #[test]
    fn side_anchor_math() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 50.0));
        assert_eq!(Side::Top.anchor(rect), pos2(50.0, 0.0));
        assert_eq!(Side::Right.anchor(rect), pos2(100.0, 25.0));
        assert_eq!(Side::Bottom.anchor(rect), pos2(50.0, 50.0));
        assert_eq!(Side::Left.anchor(rect), pos2(0.0, 25.0));
        let other = Rect::from_min_size(pos2(300.0, 10.0), vec2(100.0, 50.0));
        assert_eq!(auto_sides(rect, other), (Side::Right, Side::Left));
        assert_eq!(auto_sides(other, rect), (Side::Left, Side::Right));
        assert_eq!(nearest_side(rect, pos2(50.0, -10.0)), Side::Top);
        let canvas = Canvas::parse(SAMPLE).unwrap();
        let (from, from_side, to, to_side) = canvas.edge_endpoints(&canvas.edges[0]).unwrap();
        assert_eq!((from, from_side), (pos2(-110.0, -180.0), Side::Right));
        assert_eq!((to, to_side), (pos2(0.0, -40.0), Side::Left));
        let curve = bezier(from, from_side, to, to_side);
        assert!(distance_to_bezier(&curve, from) < 0.5);
        assert!(distance_to_bezier(&curve, to) < 0.5);
    }

    #[test]
    fn empty_and_new_nodes() {
        assert_eq!(empty_document(), "{\n\t\"nodes\": [],\n\t\"edges\": []\n}");
        let mut canvas = Canvas::default();
        canvas.nodes.push(Node::new_text(
            "abc",
            "oi",
            Rect::from_min_size(pos2(0.0, 0.0), vec2(250.0, 60.0)),
        ));
        canvas.nodes.push(Node::new_text(
            "def",
            "",
            Rect::from_min_size(pos2(400.0, 0.0), vec2(250.0, 60.0)),
        ));
        canvas.edges.push(Edge::new("e", "abc", Side::Right, "def", Side::Left));
        let text = canvas.serialize();
        assert!(text.starts_with("{\n\t\"nodes\": [\n\t\t{\n\t\t\t\"id\": \"abc\",\n\t\t\t\"type\": \"text\",\n\t\t\t\"text\": \"oi\",\n\t\t\t\"x\": 0,"));
        canvas.remove_nodes(&["abc".to_string()]);
        assert!(canvas.edges.is_empty());
        assert_eq!(new_id(1).len(), 16);
    }
}
