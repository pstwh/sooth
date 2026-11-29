use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub const SOURCE: &str = "https://github.com/zsviczian/obsidian-excalidraw-plugin/releases/tag/2.12.4";

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

fn optional_number<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(v) => number(v, serializer),
        None => serializer.serialize_none(),
    }
}

fn points<S: Serializer>(value: &Option<Vec<[f64; 2]>>, serializer: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let Some(points) = value else {
        return serializer.serialize_none();
    };
    struct Point<'a>(&'a [f64; 2]);
    impl Serialize for Point<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeTuple;
            let mut tuple = serializer.serialize_tuple(2)?;
            for v in self.0 {
                if v.fract() == 0.0 && v.abs() < 1e15 {
                    tuple.serialize_element(&(*v as i64))?;
                } else {
                    tuple.serialize_element(v)?;
                }
            }
            tuple.end()
        }
    }
    let mut seq = serializer.serialize_seq(Some(points.len()))?;
    for point in points {
        seq.serialize_element(&Point(point))?;
    }
    seq.end()
}

fn pair<S: Serializer>(value: &Option<[f64; 2]>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(pair) => serde_json::Value::Array(pair.iter().map(|v| json_number(*v)).collect()).serialize(serializer),
        None => serializer.serialize_none(),
    }
}

fn lenient_f64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value.as_f64().unwrap_or(0.0))
}

fn lenient_points<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<[f64; 2]>>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let Some(array) = value.as_array() else {
        return Ok(None);
    };
    Ok(Some(
        array
            .iter()
            .filter_map(|p| {
                let p = p.as_array()?;
                Some([p.first()?.as_f64()?, p.get(1)?.as_f64()?])
            })
            .collect(),
    ))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub x: f64,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub y: f64,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub width: f64,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub height: f64,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub angle: f64,
    #[serde(default = "default_stroke")]
    pub stroke_color: String,
    #[serde(default = "default_background")]
    pub background_color: String,
    #[serde(default = "default_fill")]
    pub fill_style: String,
    #[serde(
        deserialize_with = "lenient_f64",
        serialize_with = "number",
        default = "default_width"
    )]
    pub stroke_width: f64,
    #[serde(default = "default_stroke_style")]
    pub stroke_style: String,
    #[serde(deserialize_with = "lenient_f64", serialize_with = "number", default)]
    pub roughness: f64,
    #[serde(
        deserialize_with = "lenient_f64",
        serialize_with = "number",
        default = "default_opacity"
    )]
    pub opacity: f64,
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub frame_id: Option<String>,
    #[serde(default)]
    pub index: Option<String>,
    #[serde(default)]
    pub roundness: Option<Value>,
    #[serde(default)]
    pub seed: i64,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub version_nonce: i64,
    #[serde(default)]
    pub is_deleted: bool,
    #[serde(default)]
    pub bound_elements: Option<Vec<Value>>,
    #[serde(default)]
    pub updated: i64,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "optional_number")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub container_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_resize: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "optional_number")]
    pub line_height: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient_points",
        serialize_with = "points",
        skip_serializing_if = "Option::is_none"
    )]
    pub points: Option<Vec<[f64; 2]>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub last_committed_point: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub start_binding: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub end_binding: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub start_arrowhead: Option<Option<String>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub end_arrowhead: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elbowed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressures: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulate_pressure: Option<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub file_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "pair")]
    pub scale: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub crop: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub name: Option<Option<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_stroke() -> String {
    "#1e1e1e".into()
}

fn default_background() -> String {
    "transparent".into()
}

fn default_fill() -> String {
    "solid".into()
}

fn default_width() -> f64 {
    2.0
}

fn default_stroke_style() -> String {
    "solid".into()
}

fn default_opacity() -> f64 {
    100.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    #[serde(rename = "type", default = "scene_type")]
    pub kind: String,
    #[serde(default = "scene_version")]
    pub version: Value,
    #[serde(default = "scene_source")]
    pub source: String,
    #[serde(default)]
    pub elements: Vec<Element>,
    #[serde(rename = "appState", default)]
    pub app_state: Map<String, Value>,
    #[serde(default)]
    pub files: Map<String, Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn scene_type() -> String {
    "excalidraw".into()
}

fn scene_version() -> Value {
    Value::from(2)
}

fn scene_source() -> String {
    SOURCE.into()
}

impl Default for Scene {
    fn default() -> Self {
        let mut app_state = Map::new();
        app_state.insert("gridSize".into(), Value::Null);
        app_state.insert("viewBackgroundColor".into(), Value::from("#ffffff"));
        Self {
            kind: scene_type(),
            version: scene_version(),
            source: scene_source(),
            elements: Vec::new(),
            app_state,
            files: Map::new(),
            extra: Map::new(),
        }
    }
}

impl Scene {
    pub fn background(&self) -> String {
        self.app_state
            .get("viewBackgroundColor")
            .and_then(Value::as_str)
            .unwrap_or("#ffffff")
            .to_string()
    }

    pub fn is_dark(&self) -> bool {
        self.app_state.get("theme").and_then(Value::as_str) == Some("dark")
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.app_state
            .insert("theme".into(), Value::from(if dark { "dark" } else { "light" }));
    }

    pub fn find(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.id == id)
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.elements.iter().position(|e| e.id == id)
    }

    pub fn repair_indices(&mut self) {
        let mut keys: Vec<Option<String>> = self.elements.iter().map(|e| e.index.clone()).collect();
        crate::fractional::repair(&mut keys);
        for (element, key) in self.elements.iter_mut().zip(keys) {
            element.index = key;
        }
    }

    pub fn to_json(&self) -> String {
        let mut buffer = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
        if self.serialize(&mut serializer).is_err() {
            return String::new();
        }
        String::from_utf8(buffer).unwrap_or_default()
    }
}

pub struct Random(u64);

impl Default for Random {
    fn default() -> Self {
        Self::new()
    }
}

impl Random {
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        let counter = COUNTER.fetch_add(0x9E37_79B9, std::sync::atomic::Ordering::Relaxed);
        Self(nanos ^ counter ^ 0x2545_F491_4F6C_DD1D)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn int(&mut self) -> i64 {
        (self.next_u64() % 2_147_483_647) as i64
    }

    pub fn id(&mut self) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
        (0..21)
            .map(|_| ALPHABET[(self.next_u64() % ALPHABET.len() as u64) as usize] as char)
            .collect()
    }

    pub fn short_id(&mut self) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        (0..8)
            .map(|_| ALPHABET[(self.next_u64() % ALPHABET.len() as u64) as usize] as char)
            .collect()
    }
}

static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x1234_5678);

pub fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct Style {
    pub stroke_color: String,
    pub background_color: String,
    pub fill_style: String,
    pub stroke_width: f64,
    pub stroke_style: String,
    pub roughness: f64,
    pub opacity: f64,
    pub font_size: f64,
    pub font_family: i64,
    pub text_align: String,
    pub start_arrowhead: Option<String>,
    pub end_arrowhead: Option<String>,
    pub sharp: bool,
    pub arrow_type: String,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke_color: "#1e1e1e".into(),
            background_color: "transparent".into(),
            fill_style: "solid".into(),
            stroke_width: 2.0,
            stroke_style: "solid".into(),
            roughness: 1.0,
            opacity: 100.0,
            font_size: 20.0,
            font_family: 5,
            text_align: "left".into(),
            start_arrowhead: None,
            end_arrowhead: Some("arrow".into()),
            sharp: false,
            arrow_type: "round".into(),
        }
    }
}

impl Style {
    pub fn from_app_state(state: &Map<String, Value>) -> Self {
        let mut style = Self::default();
        let text = |key: &str| state.get(key).and_then(Value::as_str).map(str::to_string);
        let num = |key: &str| state.get(key).and_then(Value::as_f64);
        if let Some(v) = text("currentItemStrokeColor") {
            style.stroke_color = v;
        }
        if let Some(v) = text("currentItemBackgroundColor") {
            style.background_color = v;
        }
        if let Some(v) = text("currentItemFillStyle") {
            style.fill_style = v;
        }
        if let Some(v) = num("currentItemStrokeWidth") {
            style.stroke_width = v;
        }
        if let Some(v) = text("currentItemStrokeStyle") {
            style.stroke_style = v;
        }
        if let Some(v) = num("currentItemRoughness") {
            style.roughness = v;
        }
        if let Some(v) = num("currentItemOpacity") {
            style.opacity = v;
        }
        if let Some(v) = num("currentItemFontSize") {
            style.font_size = v;
        }
        if let Some(v) = state.get("currentItemFontFamily").and_then(Value::as_i64) {
            style.font_family = v;
        }
        if let Some(v) = text("currentItemTextAlign") {
            style.text_align = v;
        }
        if let Some(v) = state.get("currentItemStartArrowhead") {
            style.start_arrowhead = v.as_str().map(str::to_string);
        }
        if let Some(v) = state.get("currentItemEndArrowhead") {
            style.end_arrowhead = v.as_str().map(str::to_string);
        }
        if let Some(v) = text("currentItemRoundness") {
            style.sharp = v == "sharp";
        }
        if let Some(v) = text("currentItemArrowType")
            && matches!(v.as_str(), "sharp" | "round" | "elbow")
        {
            style.arrow_type = v;
        }
        style
    }

    pub fn write_app_state(&self, state: &mut Map<String, Value>) {
        state.insert("currentItemStrokeColor".into(), self.stroke_color.clone().into());
        state.insert(
            "currentItemBackgroundColor".into(),
            self.background_color.clone().into(),
        );
        state.insert("currentItemFillStyle".into(), self.fill_style.clone().into());
        state.insert("currentItemStrokeWidth".into(), json_number(self.stroke_width));
        state.insert("currentItemStrokeStyle".into(), self.stroke_style.clone().into());
        state.insert("currentItemRoughness".into(), json_number(self.roughness));
        state.insert("currentItemOpacity".into(), json_number(self.opacity));
        state.insert("currentItemFontSize".into(), json_number(self.font_size));
        state.insert("currentItemFontFamily".into(), self.font_family.into());
        state.insert("currentItemTextAlign".into(), self.text_align.clone().into());
        state.insert(
            "currentItemStartArrowhead".into(),
            self.start_arrowhead.clone().map(Value::from).unwrap_or(Value::Null),
        );
        state.insert(
            "currentItemEndArrowhead".into(),
            self.end_arrowhead.clone().map(Value::from).unwrap_or(Value::Null),
        );
        state.insert(
            "currentItemRoundness".into(),
            Value::from(if self.sharp { "sharp" } else { "round" }),
        );
        state.insert("currentItemArrowType".into(), self.arrow_type.clone().into());
    }
}

pub fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}

pub fn new_element(kind: &str, x: f64, y: f64, style: &Style, random: &mut Random) -> Element {
    let linear = matches!(kind, "line" | "arrow");
    let roundness = match kind {
        "arrow" => (style.arrow_type == "round").then(|| serde_json::json!({ "type": 2 })),
        _ if style.sharp => None,
        "rectangle" | "image" | "frame" | "embeddable" | "iframe" => Some(serde_json::json!({ "type": 3 })),
        "diamond" | "line" => Some(serde_json::json!({ "type": 2 })),
        _ => None,
    };
    let mut element = Element {
        id: random.id(),
        kind: kind.to_string(),
        x,
        y,
        width: 0.0,
        height: 0.0,
        angle: 0.0,
        stroke_color: style.stroke_color.clone(),
        background_color: if matches!(kind, "text" | "image" | "line" | "arrow" | "freedraw") && kind != "line" {
            "transparent".into()
        } else {
            style.background_color.clone()
        },
        fill_style: style.fill_style.clone(),
        stroke_width: style.stroke_width,
        stroke_style: style.stroke_style.clone(),
        roughness: style.roughness,
        opacity: style.opacity,
        group_ids: Vec::new(),
        frame_id: None,
        index: None,
        roundness,
        seed: random.int(),
        version: 1,
        version_nonce: random.int(),
        is_deleted: false,
        bound_elements: None,
        updated: now_millis(),
        link: None,
        locked: false,
        text: None,
        font_size: None,
        font_family: None,
        text_align: None,
        vertical_align: None,
        container_id: None,
        original_text: None,
        auto_resize: None,
        line_height: None,
        points: None,
        last_committed_point: None,
        start_binding: None,
        end_binding: None,
        start_arrowhead: None,
        end_arrowhead: None,
        elbowed: None,
        pressures: None,
        simulate_pressure: None,
        file_id: None,
        scale: None,
        crop: None,
        name: None,
        extra: Map::new(),
    };
    if linear {
        element.points = Some(vec![[0.0, 0.0]]);
        element.last_committed_point = Some(Value::Null);
        element.start_binding = Some(Value::Null);
        element.end_binding = Some(Value::Null);
        if kind == "arrow" {
            element.start_arrowhead = Some(style.start_arrowhead.clone());
            element.end_arrowhead = Some(style.end_arrowhead.clone());
            element.elbowed = Some(style.arrow_type == "elbow");
        } else {
            element.start_arrowhead = Some(None);
            element.end_arrowhead = Some(None);
            element.extra.insert("polygon".into(), Value::Bool(false));
        }
    }
    if kind == "freedraw" {
        element.points = Some(vec![[0.0, 0.0]]);
        element.pressures = Some(Vec::new());
        element.simulate_pressure = Some(true);
        element.last_committed_point = Some(Value::Null);
    }
    if kind == "text" {
        element.text = Some(String::new());
        element.original_text = Some(String::new());
        element.font_size = Some(style.font_size);
        element.font_family = Some(style.font_family);
        element.text_align = Some(style.text_align.clone());
        element.vertical_align = Some("top".into());
        element.container_id = Some(None);
        element.auto_resize = Some(true);
        element.line_height = Some(1.25);
    }
    if kind == "image" {
        element.stroke_color = "transparent".into();
        element.file_id = Some(None);
        element.scale = Some([1.0, 1.0]);
        element.crop = Some(Value::Null);
        element.extra.insert("status".into(), Value::from("saved"));
    }
    element
}

impl Element {
    pub fn is_linear(&self) -> bool {
        matches!(self.kind.as_str(), "line" | "arrow")
    }

    pub fn has_points(&self) -> bool {
        matches!(self.kind.as_str(), "line" | "arrow" | "freedraw")
    }

    pub fn touch(&mut self, random: &mut Random) {
        self.version += 1;
        self.version_nonce = random.int();
        self.updated = now_millis();
    }

    pub fn label_anchor(&self) -> Option<(f64, f64)> {
        if !self.is_linear() {
            return None;
        }
        let points = self.points.as_ref()?;
        let middle = *points.get(points.len() / 2)?;
        let previous = *points.get(points.len().saturating_sub(1) / 2)?;
        let (mx, my) = if points.len() % 2 == 0 {
            ((middle[0] + previous[0]) / 2.0, (middle[1] + previous[1]) / 2.0)
        } else {
            (middle[0], middle[1])
        };
        Some((self.x + mx, self.y + my))
    }

    pub fn container(&self) -> Option<&str> {
        self.container_id.as_ref().and_then(|c| c.as_deref())
    }

    pub fn file(&self) -> Option<&str> {
        self.file_id.as_ref().and_then(|c| c.as_deref())
    }

    pub fn bound_text_id(&self) -> Option<String> {
        self.bound_elements.as_ref().and_then(|list| {
            list.iter()
                .find(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .and_then(|b| b.get("id").and_then(Value::as_str))
                .map(str::to_string)
        })
    }

    pub fn bound_ids(&self, kind: &str) -> Vec<String> {
        self.bound_elements
            .as_ref()
            .map(|list| {
                list.iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some(kind))
                    .filter_map(|b| b.get("id").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn add_bound(&mut self, id: &str, kind: &str) {
        let list = self.bound_elements.get_or_insert_with(Vec::new);
        if !list.iter().any(|b| b.get("id").and_then(Value::as_str) == Some(id)) {
            list.push(serde_json::json!({ "id": id, "type": kind }));
        }
    }

    pub fn remove_bound(&mut self, id: &str) {
        if let Some(list) = self.bound_elements.as_mut() {
            list.retain(|b| b.get("id").and_then(Value::as_str) != Some(id));
        }
    }

    pub fn binding_target(binding: &Option<Value>) -> Option<String> {
        binding
            .as_ref()
            .and_then(|b| b.get("elementId"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn points_bounds(&self) -> (f64, f64, f64, f64) {
        let points = self.points.as_deref().unwrap_or(&[]);
        if points.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let mut bounds = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in points {
            bounds.0 = bounds.0.min(p[0]);
            bounds.1 = bounds.1.min(p[1]);
            bounds.2 = bounds.2.max(p[0]);
            bounds.3 = bounds.3.max(p[1]);
        }
        bounds
    }

    pub fn local_bounds(&self) -> (f64, f64, f64, f64) {
        if self.has_points() {
            let (x1, y1, x2, y2) = self.points_bounds();
            (self.x + x1, self.y + y1, self.x + x2, self.y + y2)
        } else {
            let (x1, x2) = if self.width < 0.0 {
                (self.x + self.width, self.x)
            } else {
                (self.x, self.x + self.width)
            };
            let (y1, y2) = if self.height < 0.0 {
                (self.y + self.height, self.y)
            } else {
                (self.y, self.y + self.height)
            };
            (x1, y1, x2, y2)
        }
    }

    pub fn center(&self) -> (f64, f64) {
        let (x1, y1, x2, y2) = self.local_bounds();
        ((x1 + x2) / 2.0, (y1 + y2) / 2.0)
    }

    pub fn rotated_bounds(&self) -> (f64, f64, f64, f64) {
        let (x1, y1, x2, y2) = self.local_bounds();
        if self.angle == 0.0 {
            return (x1, y1, x2, y2);
        }
        let (cx, cy) = self.center();
        let corners = [(x1, y1), (x2, y1), (x2, y2), (x1, y2)];
        let mut bounds = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (x, y) in corners {
            let (rx, ry) = rotate(x, y, cx, cy, self.angle);
            bounds.0 = bounds.0.min(rx);
            bounds.1 = bounds.1.min(ry);
            bounds.2 = bounds.2.max(rx);
            bounds.3 = bounds.3.max(ry);
        }
        bounds
    }

    pub fn normalize_points(&mut self) {
        let Some(points) = self.points.as_mut() else {
            return;
        };
        if points.is_empty() {
            return;
        }
        let (ox, oy) = (points[0][0], points[0][1]);
        if ox != 0.0 || oy != 0.0 {
            for p in points.iter_mut() {
                p[0] -= ox;
                p[1] -= oy;
            }
            self.x += ox;
            self.y += oy;
        }
        let (x1, y1, x2, y2) = self.points_bounds();
        self.width = x2 - x1;
        self.height = y2 - y1;
    }

    pub fn display_text(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }
}

pub fn rotate(x: f64, y: f64, cx: f64, cy: f64, angle: f64) -> (f64, f64) {
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_roundtrip_keeps_nulls_and_unknown_fields() {
        let raw = r##"{"id":"a","type":"text","x":1,"y":2.5,"width":10,"height":20,"angle":0,"strokeColor":"#1e1e1e","backgroundColor":"transparent","fillStyle":"solid","strokeWidth":2,"strokeStyle":"solid","roughness":1,"opacity":100,"groupIds":[],"frameId":null,"index":"a0","roundness":null,"seed":1,"version":2,"versionNonce":3,"isDeleted":false,"boundElements":null,"updated":5,"link":null,"locked":false,"text":"hi","fontSize":20,"fontFamily":5,"textAlign":"left","verticalAlign":"top","containerId":null,"originalText":"hi","autoResize":true,"lineHeight":1.25,"rawText":"hi","customData":{"k":1}}"##;
        let element: Element = serde_json::from_str(raw).unwrap();
        assert_eq!(element.container_id, Some(None));
        let back = serde_json::to_value(&element).unwrap();
        let original: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(back, original);
    }

    #[test]
    fn rectangle_has_no_text_fields() {
        let mut random = Random::new();
        let element = new_element("rectangle", 0.0, 0.0, &Style::default(), &mut random);
        let value = serde_json::to_value(&element).unwrap();
        assert!(value.get("text").is_none());
        assert!(value.get("containerId").is_none());
        assert_eq!(value.get("frameId"), Some(&Value::Null));
    }
}
