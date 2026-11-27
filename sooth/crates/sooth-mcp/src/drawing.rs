use std::collections::HashMap;

use excalidraw_format::document::Document;
use excalidraw_format::elbow;
use excalidraw_format::scene::{Element, Random, Style, new_element};
use serde_json::{Value, json};

const CHAR_WIDTH: f64 = 0.55;
const LINE_HEIGHT: f64 = 1.25;
const PADDING: f64 = 5.0;

fn label_of(document: &Document, element: &Element) -> Option<String> {
    let text_id = element.bound_text_id()?;
    let text = document.scene.find(&text_id)?;
    text.original_text.clone().or(text.text.clone())
}

pub fn summarize(document: &Document) -> Value {
    let elements: Vec<Value> = document
        .scene
        .elements
        .iter()
        .filter(|e| !e.is_deleted && e.container().is_none())
        .map(|e| {
            let mut item = json!({
                "id": e.id,
                "type": e.kind,
                "x": e.x.round(),
                "y": e.y.round(),
                "width": e.width.round(),
                "height": e.height.round(),
            });
            let object = item.as_object_mut().expect("object");
            if e.kind == "text" {
                object.insert("text".into(), json!(e.original_text.clone().or(e.text.clone())));
            } else if let Some(label) = label_of(document, e) {
                object.insert("label".into(), json!(label));
            }
            if e.stroke_color != "#1e1e1e" {
                object.insert("strokeColor".into(), json!(e.stroke_color));
            }
            if e.background_color != "transparent" {
                object.insert("backgroundColor".into(), json!(e.background_color));
            }
            if e.stroke_style != "solid" {
                object.insert("strokeStyle".into(), json!(e.stroke_style));
            }
            if matches!(e.kind.as_str(), "arrow" | "line") {
                if let Some(from) = Element::binding_target(&e.start_binding) {
                    object.insert("from".into(), json!(from));
                }
                if let Some(to) = Element::binding_target(&e.end_binding) {
                    object.insert("to".into(), json!(to));
                }
                if e.elbowed == Some(true) {
                    object.insert("arrowType".into(), json!("elbow"));
                }
            }
            if e.kind == "image" {
                object.insert("image".into(), json!(true));
            }
            item
        })
        .collect();
    json!({ "elements": elements, "count": elements.len() })
}

fn text_size(text: &str, font_size: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.split('\n').collect();
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
    (
        (longest * font_size * CHAR_WIDTH).max(font_size),
        lines.len() as f64 * font_size * LINE_HEIGHT,
    )
}

fn wrap(text: &str, font_size: f64, max_width: f64) -> String {
    let per_line = ((max_width / (font_size * CHAR_WIDTH)).floor() as usize).max(4);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if candidate.chars().count() > per_line && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        out.push(line);
    }
    out.join("\n")
}

fn style_from(op: &Value) -> Style {
    let mut style = Style::default();
    if let Some(v) = op.get("strokeColor").and_then(Value::as_str) {
        style.stroke_color = v.to_string();
    }
    if let Some(v) = op.get("backgroundColor").and_then(Value::as_str) {
        style.background_color = v.to_string();
        style.fill_style = "solid".into();
    }
    if let Some(v) = op.get("fillStyle").and_then(Value::as_str) {
        style.fill_style = v.to_string();
    }
    if let Some(v) = op.get("strokeStyle").and_then(Value::as_str) {
        style.stroke_style = v.to_string();
    }
    if let Some(v) = op.get("fontSize").and_then(Value::as_f64) {
        style.font_size = v;
    }
    if let Some(v) = op.get("arrowType").and_then(Value::as_str) {
        style.arrow_type = v.to_string();
    }
    style
}

fn layout_label(document: &mut Document, container_id: &str) {
    let Some(container) = document.scene.find(container_id).cloned() else {
        return;
    };
    let Some(text_id) = container.bound_text_id() else {
        return;
    };
    let Some(text) = document.scene.find(&text_id).cloned() else {
        return;
    };
    let font_size = text.font_size.unwrap_or(20.0);
    let original = text.original_text.clone().or(text.text.clone()).unwrap_or_default();
    let (cx, cy, max_width) = if matches!(container.kind.as_str(), "arrow" | "line") {
        let points = container.points.clone().unwrap_or_default();
        let middle = points.get(points.len() / 2).copied().unwrap_or([0.0, 0.0]);
        let previous = points
            .get(points.len().saturating_sub(1) / 2)
            .copied()
            .unwrap_or([0.0, 0.0]);
        let (mx, my) = if points.len() % 2 == 0 {
            ((middle[0] + previous[0]) / 2.0, (middle[1] + previous[1]) / 2.0)
        } else {
            (middle[0], middle[1])
        };
        (container.x + mx, container.y + my, 220.0)
    } else {
        let factor = match container.kind.as_str() {
            "ellipse" => std::f64::consts::FRAC_1_SQRT_2,
            "diamond" => 0.5,
            _ => 1.0,
        };
        (
            container.x + container.width / 2.0,
            container.y + container.height / 2.0,
            (container.width * factor - PADDING * 2.0).max(font_size),
        )
    };
    let wrapped = wrap(&original, font_size, max_width);
    let (width, height) = text_size(&wrapped, font_size);
    if let Some(t) = document.scene.find_mut(&text_id) {
        t.text = Some(wrapped);
        t.width = width;
        t.height = height;
        t.x = cx - width / 2.0;
        t.y = cy - height / 2.0;
    }
}

fn set_label(document: &mut Document, container_id: &str, label: &str, random: &mut Random) {
    let existing = document
        .scene
        .find(container_id)
        .and_then(|c| c.bound_text_id())
        .filter(|id| document.scene.find(id).is_some());
    match existing {
        Some(text_id) => {
            if let Some(t) = document.scene.find_mut(&text_id) {
                t.original_text = Some(label.to_string());
                t.text = Some(label.to_string());
                t.touch(random);
            }
        }
        None => {
            let Some(container) = document.scene.find(container_id).cloned() else {
                return;
            };
            let style = Style {
                stroke_color: container.stroke_color.clone(),
                font_size: if matches!(container.kind.as_str(), "arrow" | "line") {
                    16.0
                } else {
                    20.0
                },
                ..Style::default()
            };
            let mut text = new_element("text", container.x, container.y, &style, random);
            text.text = Some(label.to_string());
            text.original_text = Some(label.to_string());
            text.container_id = Some(Some(container_id.to_string()));
            text.text_align = Some("center".into());
            text.vertical_align = Some("middle".into());
            text.auto_resize = Some(true);
            let text_id = text.id.clone();
            let position = document
                .scene
                .elements
                .iter()
                .position(|e| e.id == container_id)
                .map(|p| p + 1)
                .unwrap_or(document.scene.elements.len());
            document.scene.elements.insert(position, text);
            if let Some(c) = document.scene.find_mut(container_id) {
                c.add_bound(&text_id, "text");
            }
        }
    }
    layout_label(document, container_id);
}

fn anchors(element: &Element) -> [(f64, f64, elbow::Dir); 4] {
    let (x1, y1, x2, y2) = element.local_bounds();
    let (cx, cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
    [
        (cx, y1, elbow::Dir::Up),
        (x2, cy, elbow::Dir::Right),
        (cx, y2, elbow::Dir::Down),
        (x1, cy, elbow::Dir::Left),
    ]
}

fn facing(from: &Element, to: &Element) -> ((f64, f64, elbow::Dir), (f64, f64, elbow::Dir)) {
    let (fx, fy) = from.center();
    let (tx, ty) = to.center();
    let horizontal = (tx - fx).abs() >= (ty - fy).abs();
    let (a, b) = match (horizontal, tx >= fx, ty >= fy) {
        (true, true, _) => (1, 3),
        (true, false, _) => (3, 1),
        (false, _, true) => (2, 0),
        (false, _, false) => (0, 2),
    };
    (anchors(from)[a], anchors(to)[b])
}

fn route_arrow(document: &mut Document, arrow_id: &str) {
    let Some(arrow) = document.scene.find(arrow_id).cloned() else {
        return;
    };
    let from = Element::binding_target(&arrow.start_binding).and_then(|id| document.scene.find(&id).cloned());
    let to = Element::binding_target(&arrow.end_binding).and_then(|id| document.scene.find(&id).cloned());
    let (Some(from), Some(to)) = (from, to) else {
        return;
    };
    let ((sx, sy, sdir), (ex, ey, edir)) = facing(&from, &to);
    let points: Vec<(f64, f64)> = if arrow.elbowed == Some(true) {
        elbow::route((sx, sy), Some(sdir), (ex, ey), Some(edir))
    } else {
        vec![(sx, sy), (ex, ey)]
    };
    if let Some(a) = document.scene.find_mut(arrow_id) {
        a.x = sx;
        a.y = sy;
        a.points = Some(points.iter().map(|(x, y)| [x - sx, y - sy]).collect());
        a.normalize_points();
    }
    layout_label(document, arrow_id);
}

fn resolve<'a>(refs: &'a HashMap<String, String>, value: &'a str) -> &'a str {
    refs.get(value).map(String::as_str).unwrap_or(value)
}

pub fn apply(document: &mut Document, operations: &[Value]) -> Result<Value, String> {
    let mut random = Random::new();
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut created = serde_json::Map::new();
    let mut touched: Vec<String> = Vec::new();
    let mut counts = (0usize, 0usize, 0usize, 0usize);
    for (index, op) in operations.iter().enumerate() {
        let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let field = |name: &str| op.get(name).and_then(Value::as_f64);
        match kind {
            "add" => {
                let shape = op.get("type").and_then(Value::as_str).unwrap_or("rectangle");
                if !matches!(shape, "rectangle" | "ellipse" | "diamond" | "text") {
                    return Err(format!("operação {index}: tipo não suportado {shape}"));
                }
                let style = style_from(op);
                let (x, y) = (field("x").unwrap_or(0.0), field("y").unwrap_or(0.0));
                let mut element = new_element(shape, x, y, &style, &mut random);
                if shape == "text" {
                    let content = op
                        .get("text")
                        .or_else(|| op.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let (w, h) = text_size(content, style.font_size);
                    element.text = Some(content.to_string());
                    element.original_text = Some(content.to_string());
                    element.width = w;
                    element.height = h;
                } else {
                    element.width = field("width").unwrap_or(200.0);
                    element.height = field("height").unwrap_or(80.0);
                }
                let id = element.id.clone();
                document.scene.elements.push(element);
                if shape != "text"
                    && let Some(label) = op.get("label").or_else(|| op.get("text")).and_then(Value::as_str)
                {
                    set_label(document, &id, label, &mut random);
                }
                if let Some(name) = op.get("ref").and_then(Value::as_str) {
                    refs.insert(name.to_string(), id.clone());
                    created.insert(name.to_string(), json!(id));
                } else {
                    created.insert(format!("#{index}"), json!(id));
                }
                counts.0 += 1;
            }
            "connect" => {
                let from = op
                    .get("from")
                    .and_then(Value::as_str)
                    .ok_or(format!("operação {index}: falta from"))?;
                let to = op
                    .get("to")
                    .and_then(Value::as_str)
                    .ok_or(format!("operação {index}: falta to"))?;
                let (from, to) = (resolve(&refs, from).to_string(), resolve(&refs, to).to_string());
                let (Some(a), Some(b)) = (document.scene.find(&from).cloned(), document.scene.find(&to).cloned())
                else {
                    return Err(format!("operação {index}: elemento não encontrado"));
                };
                let mut style = style_from(op);
                if op.get("arrowType").is_none() {
                    style.arrow_type = "sharp".into();
                }
                if let Some(head) = op.get("endArrowhead") {
                    style.end_arrowhead = head.as_str().map(str::to_string);
                }
                if let Some(head) = op.get("startArrowhead") {
                    style.start_arrowhead = head.as_str().map(str::to_string);
                }
                let ((sx, sy, _), _) = facing(&a, &b);
                let mut arrow = new_element("arrow", sx, sy, &style, &mut random);
                arrow.start_binding = Some(json!({ "elementId": from, "focus": 0, "gap": 1 }));
                arrow.end_binding = Some(json!({ "elementId": to, "focus": 0, "gap": 1 }));
                let id = arrow.id.clone();
                document.scene.elements.push(arrow);
                for target in [&from, &to] {
                    if let Some(e) = document.scene.find_mut(target) {
                        e.add_bound(&id, "arrow");
                    }
                }
                route_arrow(document, &id);
                if let Some(label) = op.get("label").and_then(Value::as_str) {
                    set_label(document, &id, label, &mut random);
                }
                if let Some(name) = op.get("ref").and_then(Value::as_str) {
                    refs.insert(name.to_string(), id.clone());
                    created.insert(name.to_string(), json!(id));
                } else {
                    created.insert(format!("#{index}"), json!(id));
                }
                counts.1 += 1;
            }
            "update" => {
                let id = op
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or(format!("operação {index}: falta id"))?;
                let id = resolve(&refs, id).to_string();
                let Some(element) = document.scene.find_mut(&id) else {
                    return Err(format!("operação {index}: elemento {id} não encontrado"));
                };
                if let Some(v) = field("x") {
                    element.x = v;
                }
                if let Some(v) = field("y") {
                    element.y = v;
                }
                if let Some(v) = field("width") {
                    element.width = v;
                }
                if let Some(v) = field("height") {
                    element.height = v;
                }
                if let Some(v) = op.get("strokeColor").and_then(Value::as_str) {
                    element.stroke_color = v.to_string();
                }
                if let Some(v) = op.get("backgroundColor").and_then(Value::as_str) {
                    element.background_color = v.to_string();
                    if element.fill_style == "hachure" {
                        element.fill_style = "solid".into();
                    }
                }
                if let Some(v) = op.get("strokeStyle").and_then(Value::as_str) {
                    element.stroke_style = v.to_string();
                }
                element.touch(&mut random);
                let is_text = element.kind == "text";
                if let Some(content) = op.get("text").or_else(|| op.get("label")).and_then(Value::as_str) {
                    if is_text {
                        let size = element.font_size.unwrap_or(20.0);
                        let (w, h) = text_size(content, size);
                        element.text = Some(content.to_string());
                        element.original_text = Some(content.to_string());
                        element.width = w;
                        element.height = h;
                    } else {
                        set_label(document, &id, content, &mut random);
                    }
                }
                layout_label(document, &id);
                if ["x", "y", "width", "height"].iter().any(|k| op.get(*k).is_some()) {
                    touched.push(id);
                }
                counts.2 += 1;
            }
            "delete" => {
                let id = op
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or(format!("operação {index}: falta id"))?;
                let id = resolve(&refs, id).to_string();
                let text = document.scene.find(&id).and_then(|e| e.bound_text_id());
                for target in std::iter::once(id.clone()).chain(text) {
                    if let Some(e) = document.scene.find_mut(&target) {
                        e.is_deleted = true;
                        e.touch(&mut random);
                    }
                }
                counts.3 += 1;
            }
            other => return Err(format!("operação {index}: op desconhecida {other}")),
        }
    }
    let arrows: Vec<String> = document
        .scene
        .elements
        .iter()
        .filter(|e| !e.is_deleted && e.kind == "arrow")
        .filter(|e| {
            [&e.start_binding, &e.end_binding]
                .iter()
                .filter_map(|b| Element::binding_target(b))
                .any(|t| touched.contains(&t))
        })
        .map(|e| e.id.clone())
        .collect();
    for id in arrows {
        route_arrow(document, &id);
    }
    Ok(json!({
        "created": created,
        "added": counts.0,
        "connected": counts.1,
        "updated": counts.2,
        "deleted": counts.3,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use excalidraw_format::document::Format;

    #[test]
    fn builds_a_small_diagram() {
        let mut document = Document::empty(Format::Markdown);
        let ops: Vec<Value> = serde_json::from_str(
            r#"[
                {"op":"add","type":"rectangle","ref":"a","x":0,"y":0,"width":200,"height":80,"label":"Agente"},
                {"op":"add","type":"ellipse","ref":"b","x":400,"y":0,"label":"Humano aprova?"},
                {"op":"connect","from":"a","to":"b","label":"pede"},
                {"op":"update","id":"b","y":200}
            ]"#,
        )
        .unwrap();
        let result = apply(&mut document, &ops).unwrap();
        assert_eq!(result["added"], 2);
        let summary = summarize(&document);
        let elements = summary["elements"].as_array().unwrap();
        assert_eq!(elements.len(), 3);
        let arrow = elements.iter().find(|e| e["type"] == "arrow").unwrap();
        assert_eq!(arrow["label"], "pede");
        let a = result["created"]["a"].as_str().unwrap();
        assert_eq!(arrow["from"], a);
        let b_id = result["created"]["b"].as_str().unwrap();
        let moved = document.scene.find(b_id).unwrap();
        assert_eq!(moved.y, 200.0);
        let arrow_element = document.scene.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let last = arrow_element.points.as_ref().unwrap().last().unwrap();
        assert!(
            (arrow_element.y + last[1] - (moved.y + moved.height / 2.0)).abs() < 1e-6
                || (arrow_element.y + last[1] - moved.y).abs() < 1e-6
        );
        let text = document.serialize(true);
        let parsed = Document::parse(&text, Format::Markdown).unwrap();
        assert_eq!(parsed.scene.elements.len(), document.scene.elements.len());
    }
}
