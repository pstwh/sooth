use std::collections::HashSet;
use std::sync::Arc;

use sooth_api::egui::epaint::{Galley, Mesh, PathShape, PathStroke, TextShape, Vertex};
use sooth_api::egui::{self, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, TextureId, Vec2, pos2, vec2};
use sooth_api::theme;

use crate::scene::{Element, Scene, rotate};

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub origin: Pos2,
    pub zoom: f32,
}

impl Camera {
    pub fn to_screen(&self, x: f64, y: f64) -> Pos2 {
        pos2(
            self.origin.x + x as f32 * self.zoom,
            self.origin.y + y as f32 * self.zoom,
        )
    }

    pub fn to_scene(&self, pos: Pos2) -> (f64, f64) {
        (
            ((pos.x - self.origin.x) / self.zoom) as f64,
            ((pos.y - self.origin.y) / self.zoom) as f64,
        )
    }

    pub fn fit(bounds: (f64, f64, f64, f64), viewport: Rect, padding: f32, max_zoom: f32) -> Self {
        let width = (bounds.2 - bounds.0).max(1.0) as f32;
        let height = (bounds.3 - bounds.1).max(1.0) as f32;
        let available = viewport.shrink(padding);
        let zoom = (available.width() / width)
            .min(available.height() / height)
            .clamp(0.02, max_zoom);
        let center = ((bounds.0 + bounds.2) / 2.0, (bounds.1 + bounds.3) / 2.0);
        let origin = viewport.center() - vec2(center.0 as f32 * zoom, center.1 as f32 * zoom);
        Self { origin, zoom }
    }
}

pub trait Textures {
    fn texture(&mut self, file_id: &str) -> Option<(TextureId, Vec2)>;
}

pub struct NoTextures;

impl Textures for NoTextures {
    fn texture(&mut self, _file_id: &str) -> Option<(TextureId, Vec2)> {
        None
    }
}

pub fn parse_color(value: &str) -> Color32 {
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") || value.is_empty() {
        return Color32::TRANSPARENT;
    }
    if let Some(hex) = value.strip_prefix('#') {
        let digit = |i: usize, len: usize| u8::from_str_radix(hex.get(i..i + len).unwrap_or("0"), 16).unwrap_or(0);
        return match hex.len() {
            3 => Color32::from_rgb(digit(0, 1) * 17, digit(1, 1) * 17, digit(2, 1) * 17),
            4 => {
                Color32::from_rgba_unmultiplied(digit(0, 1) * 17, digit(1, 1) * 17, digit(2, 1) * 17, digit(3, 1) * 17)
            }
            6 => Color32::from_rgb(digit(0, 2), digit(2, 2), digit(4, 2)),
            8 => Color32::from_rgba_unmultiplied(digit(0, 2), digit(2, 2), digit(4, 2), digit(6, 2)),
            _ => Color32::BLACK,
        };
    }
    if let Some(inner) = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb(")) {
        let parts: Vec<f32> = inner
            .trim_end_matches(')')
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        if parts.len() >= 3 {
            let alpha = parts.get(3).map(|a| (a * 255.0) as u8).unwrap_or(255);
            return Color32::from_rgba_unmultiplied(parts[0] as u8, parts[1] as u8, parts[2] as u8, alpha);
        }
    }
    match value.to_ascii_lowercase().as_str() {
        "white" => Color32::WHITE,
        "black" => Color32::BLACK,
        "red" => Color32::RED,
        "green" => Color32::from_rgb(0, 128, 0),
        "blue" => Color32::BLUE,
        "yellow" => Color32::YELLOW,
        "gray" | "grey" => Color32::GRAY,
        "orange" => Color32::from_rgb(255, 165, 0),
        _ => Color32::BLACK,
    }
}

pub fn dark_filter(color: Color32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let invert = |c: u8| 0.93 * 255.0 - 0.86 * c as f32;
    let (r, g, b) = (invert(r), invert(g), invert(b));
    let nr = -0.574 * r + 1.43 * g + 0.144 * b;
    let ng = 0.426 * r + 0.43 * g + 0.144 * b;
    let nb = 0.426 * r + 1.43 * g - 0.856 * b;
    let clamp = |v: f32| v.clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(clamp(nr), clamp(ng), clamp(nb), a)
}

pub struct Context {
    pub camera: Camera,
    pub dark: bool,
    pub clip: Rect,
    pub hidden: HashSet<String>,
}

impl Context {
    fn color(&self, value: &str, opacity: f32) -> Color32 {
        let color = parse_color(value);
        let color = if self.dark { dark_filter(color) } else { color };
        color.gamma_multiply(opacity)
    }
}

struct Noise(u64);

impl Noise {
    fn new(seed: i64, pass: u64) -> Self {
        Self((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (pass + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9) | 1)
    }

    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) as f32 * 2.0 - 1.0
    }
}

fn corner_radius(element: &Element, size: f64) -> f64 {
    let Some(roundness) = &element.roundness else {
        return 0.0;
    };
    if roundness.is_null() {
        return 0.0;
    }
    let kind = roundness.get("type").and_then(|v| v.as_i64()).unwrap_or(3);
    if kind == 3 {
        let fixed = roundness.get("value").and_then(|v| v.as_f64()).unwrap_or(32.0);
        let cutoff = fixed / 0.25;
        if size <= cutoff { size * 0.25 } else { fixed }
    } else {
        size * 0.25
    }
}

fn arc(out: &mut Vec<(f64, f64)>, cx: f64, cy: f64, r: f64, start: f64, steps: usize) {
    for i in 0..=steps {
        let t = start + std::f64::consts::FRAC_PI_2 * i as f64 / steps as f64;
        out.push((cx + r * t.cos(), cy + r * t.sin()));
    }
}

pub fn outline(element: &Element) -> Vec<(f64, f64)> {
    let (x1, y1, x2, y2) = element.local_bounds();
    let (w, h) = (x2 - x1, y2 - y1);
    match element.kind.as_str() {
        "ellipse" => {
            let (cx, cy, rx, ry) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0, w / 2.0, h / 2.0);
            (0..64)
                .map(|i| {
                    let t = std::f64::consts::TAU * i as f64 / 64.0;
                    (cx + rx * t.cos(), cy + ry * t.sin())
                })
                .collect()
        }
        "diamond" => {
            let (cx, cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
            vec![(cx, y1), (x2, cy), (cx, y2), (x1, cy)]
        }
        _ => {
            let r = corner_radius(element, w.min(h)).min(w / 2.0).min(h / 2.0);
            if r <= 0.5 {
                return vec![(x1, y1), (x2, y1), (x2, y2), (x1, y2)];
            }
            let mut out = Vec::new();
            let half_pi = std::f64::consts::FRAC_PI_2;
            arc(&mut out, x2 - r, y1 + r, r, -half_pi, 6);
            arc(&mut out, x2 - r, y2 - r, r, 0.0, 6);
            arc(&mut out, x1 + r, y2 - r, r, half_pi, 6);
            arc(&mut out, x1 + r, y1 + r, r, 2.0 * half_pi, 6);
            out
        }
    }
}

pub fn catmull_rom(points: &[(f64, f64)], steps: usize) -> Vec<(f64, f64)> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() * steps);
    for i in 0..points.len() - 1 {
        let p0 = if i == 0 { points[0] } else { points[i - 1] };
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = if i + 2 < points.len() {
            points[i + 2]
        } else {
            points[i + 1]
        };
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            let t2 = t * t;
            let t3 = t2 * t;
            let f = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * ((2.0 * b)
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push((f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    out.push(*points.last().unwrap_or(&(0.0, 0.0)));
    out
}

pub fn linear_path(element: &Element) -> Vec<(f64, f64)> {
    let points: Vec<(f64, f64)> = element
        .points
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|p| (element.x + p[0], element.y + p[1]))
        .collect();
    let rounded = element.roundness.as_ref().is_some_and(|r| !r.is_null());
    if rounded && element.kind != "freedraw" && element.elbowed != Some(true) {
        catmull_rom(&points, 10)
    } else {
        points
    }
}

fn transform(element: &Element, points: &[(f64, f64)], camera: &Camera) -> Vec<Pos2> {
    let (cx, cy) = element.center();
    points
        .iter()
        .map(|&(x, y)| {
            let (x, y) = if element.angle != 0.0 {
                rotate(x, y, cx, cy, element.angle)
            } else {
                (x, y)
            };
            camera.to_screen(x, y)
        })
        .collect()
}

fn resample(points: &[Pos2], closed: bool, step: f32) -> Vec<Pos2> {
    let mut path: Vec<Pos2> = points.to_vec();
    if closed && let Some(first) = points.first() {
        path.push(*first);
    }
    let mut out = Vec::with_capacity(path.len() * 2);
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let count = (((b - a).length() / step).ceil() as usize).max(1);
        for i in 0..count {
            out.push(a + (b - a) * (i as f32 / count as f32));
        }
    }
    if let Some(last) = path.last() {
        out.push(*last);
    }
    out
}

fn jitter(points: &[Pos2], closed: bool, amplitude: f32, noise: &mut Noise) -> Vec<Pos2> {
    if points.len() < 2 || amplitude <= 0.0 {
        return points.to_vec();
    }
    let path = resample(points, closed, 6.0);
    let total: f32 = path.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let knot_spacing = 70.0f32;
    let knots = ((total / knot_spacing).ceil() as usize).max(1) + 2;
    let values: Vec<f32> = (0..knots).map(|_| noise.next()).collect();
    let mut out = Vec::with_capacity(path.len());
    let mut walked = 0.0;
    for i in 0..path.len() {
        if i > 0 {
            walked += (path[i] - path[i - 1]).length();
        }
        let prev = path[i.saturating_sub(1)];
        let next = path[(i + 1).min(path.len() - 1)];
        let tangent = next - prev;
        let length = tangent.length();
        let normal = if length > 0.0 {
            vec2(-tangent.y, tangent.x) / length
        } else {
            Vec2::ZERO
        };
        let position = walked / knot_spacing;
        let k = position.floor() as usize;
        let t = position - k as f32;
        let smooth = t * t * (3.0 - 2.0 * t);
        let a = values[k.min(knots - 1)];
        let b = values[(k + 1).min(knots - 1)];
        let mut offset = a + (b - a) * smooth;
        if closed {
            let fade = (total - walked).min(walked) / knot_spacing;
            if fade < 1.0 {
                offset *= fade.max(0.0);
            }
        }
        out.push(path[i] + normal * offset * amplitude);
    }
    out
}

fn stroke_polyline(painter: &Painter, points: Vec<Pos2>, stroke: Stroke, style: &str, closed: bool) {
    if points.len() < 2 || stroke.color.a() == 0 {
        return;
    }
    let mut points = points;
    if closed {
        points.push(points[0]);
    }
    match style {
        "dashed" => {
            let dash = (8.0 * stroke.width.max(1.0) / 2.0).max(4.0);
            painter.extend(Shape::dashed_line(&points, stroke, dash, dash * 1.0));
        }
        "dotted" => {
            let gap = (stroke.width * 3.0).max(3.0);
            painter.extend(Shape::dotted_line(&points, stroke.color, gap, stroke.width / 2.0 + 0.4));
        }
        _ => {
            painter.add(Shape::Path(PathShape::line(
                points,
                PathStroke::new(stroke.width, stroke.color),
            )));
        }
    }
}

fn triangulate(points: &[Pos2]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f32 = (0..n)
        .map(|i| {
            let a = points[i];
            let b = points[(i + 1) % n];
            a.x * b.y - b.x * a.y
        })
        .sum();
    let mut indices: Vec<usize> = (0..n).collect();
    if area < 0.0 {
        indices.reverse();
    }
    let mut triangles = Vec::new();
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let mut guard = 0;
    while indices.len() > 3 && guard < n * n {
        guard += 1;
        let m = indices.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (indices[(i + m - 1) % m], indices[i], indices[(i + 1) % m]);
            let (a, b, c) = (points[ia], points[ib], points[ic]);
            if cross(a, b, c) <= 0.0 {
                continue;
            }
            let inside = indices.iter().any(|&j| {
                if j == ia || j == ib || j == ic {
                    return false;
                }
                let p = points[j];
                cross(a, b, p) > 0.0 && cross(b, c, p) > 0.0 && cross(c, a, p) > 0.0
            });
            if inside {
                continue;
            }
            triangles.push([ia, ib, ic]);
            indices.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if indices.len() == 3 {
        triangles.push([indices[0], indices[1], indices[2]]);
    }
    triangles
}

fn fill_polygon(painter: &Painter, points: &[Pos2], color: Color32, convex: bool) {
    if points.len() < 3 || color.a() == 0 {
        return;
    }
    if convex {
        painter.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
        return;
    }
    let mut mesh = Mesh::default();
    for p in points {
        mesh.colored_vertex(*p, color);
    }
    for [a, b, c] in triangulate(points) {
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    painter.add(Shape::mesh(mesh));
}

fn hachure(painter: &Painter, polygon: &[Pos2], angle: f32, gap: f32, stroke: Stroke) {
    if polygon.len() < 3 || gap < 1.0 {
        return;
    }
    let (sin, cos) = angle.sin_cos();
    let rotate_in = |p: Pos2| pos2(p.x * cos + p.y * sin, -p.x * sin + p.y * cos);
    let rotate_out = |p: Pos2| pos2(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
    let rotated: Vec<Pos2> = polygon.iter().map(|&p| rotate_in(p)).collect();
    let min_y = rotated.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let max_y = rotated.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let lines = ((max_y - min_y) / gap) as usize;
    if lines > 2000 {
        return;
    }
    let mut y = min_y + gap / 2.0;
    while y < max_y {
        let mut xs: Vec<f32> = Vec::new();
        for i in 0..rotated.len() {
            let a = rotated[i];
            let b = rotated[(i + 1) % rotated.len()];
            if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                let t = (y - a.y) / (b.y - a.y);
                xs.push(a.x + (b.x - a.x) * t);
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks(2) {
            if let [x1, x2] = pair {
                painter.line_segment([rotate_out(pos2(*x1, y)), rotate_out(pos2(*x2, y))], stroke);
            }
        }
        y += gap;
    }
}

fn fill_shape(painter: &Painter, element: &Element, polygon: &[Pos2], ctx: &Context, opacity: f32, convex: bool) {
    let color = ctx.color(&element.background_color, opacity);
    if color.a() == 0 {
        return;
    }
    let zoom = ctx.camera.zoom;
    let gap = (element.stroke_width as f32 * 4.0 * zoom).max(3.0);
    let weight = (element.stroke_width as f32 / 2.0 * zoom).max(0.6);
    match element.fill_style.as_str() {
        "hachure" | "zigzag" | "zigzag-line" | "dashed" | "dots" => {
            hachure(painter, polygon, -41f32.to_radians(), gap, Stroke::new(weight, color));
        }
        "cross-hatch" => {
            hachure(painter, polygon, -41f32.to_radians(), gap, Stroke::new(weight, color));
            hachure(painter, polygon, 49f32.to_radians(), gap, Stroke::new(weight, color));
        }
        _ => fill_polygon(painter, polygon, color, convex),
    }
}

fn rough_stroke(painter: &Painter, element: &Element, points: &[Pos2], closed: bool, stroke: Stroke, ctx: &Context) {
    let roughness = element.roughness as f32;
    if roughness <= 0.0 {
        stroke_polyline(painter, points.to_vec(), stroke, &element.stroke_style, closed);
        return;
    }
    let size = points
        .iter()
        .fold(Rect::NOTHING, |rect, p| rect.union(Rect::from_min_max(*p, *p)))
        .size()
        .min_elem();
    let amplitude = (roughness * 0.9 * ctx.camera.zoom).min(size * 0.05 + 0.4);
    for pass in 0..2u64 {
        let mut noise = Noise::new(element.seed, pass);
        let jittered = jitter(points, closed, amplitude, &mut noise);
        let thin = Stroke::new(stroke.width * if pass == 0 { 1.0 } else { 0.7 }, stroke.color);
        stroke_polyline(painter, jittered, thin, &element.stroke_style, false);
    }
}

struct Head {
    tip: Pos2,
    from: Pos2,
    segment_length: f32,
}

fn arrowhead(painter: &Painter, kind: &str, head: Head, zoom: f32, stroke: Stroke, background: Color32) {
    let Head {
        tip,
        from,
        segment_length,
    } = head;
    let direction = tip - from;
    let length = direction.length();
    if length <= 0.0 {
        return;
    }
    let dir = direction / length;
    let normal = vec2(-dir.y, dir.x);
    let (base_size, multiplier) = match kind {
        "arrow" => (25.0, 0.5),
        "diamond" | "diamond_outline" => (12.0, 0.25),
        "crowfoot_one" | "crowfoot_many" | "crowfoot_one_or_many" => (15.0, 0.5),
        _ => (15.0, 0.5),
    };
    let size = (base_size * zoom).min(segment_length * multiplier);
    match kind {
        "arrow" => {
            let angle = 20f32.to_radians();
            let back = tip - dir * size;
            let spread = size * angle.tan();
            painter.line_segment([tip, back + normal * spread], stroke);
            painter.line_segment([tip, back - normal * spread], stroke);
        }
        "triangle" | "triangle_outline" => {
            let back = tip - dir * size;
            let spread = size * 25f32.to_radians().tan();
            let points = vec![tip, back + normal * spread, back - normal * spread];
            let fill = if kind == "triangle" { stroke.color } else { background };
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
        "bar" => {
            painter.line_segment([tip + normal * size / 2.0, tip - normal * size / 2.0], stroke);
        }
        "dot" | "circle" | "circle_outline" => {
            let radius = size / 2.0;
            let center = tip - dir * radius;
            if kind == "circle_outline" {
                painter.circle(center, radius, background, stroke);
            } else {
                painter.circle_filled(center, radius, stroke.color);
            }
        }
        "diamond" | "diamond_outline" => {
            let mid = tip - dir * size;
            let back = tip - dir * size * 2.0;
            let points = vec![tip, mid + normal * size / 2.0, back, mid - normal * size / 2.0];
            let fill = if kind == "diamond" { stroke.color } else { background };
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
        "crowfoot_many" | "crowfoot_one_or_many" => {
            let back = tip - dir * size;
            painter.line_segment([back, tip + normal * size / 2.0], stroke);
            painter.line_segment([back, tip - normal * size / 2.0], stroke);
            if kind == "crowfoot_one_or_many" {
                let bar = tip - dir * size * 1.3;
                painter.line_segment([bar + normal * size / 2.0, bar - normal * size / 2.0], stroke);
            }
        }
        "crowfoot_one" => {
            let bar = tip - dir * size * 0.7;
            painter.line_segment([bar + normal * size / 2.0, bar - normal * size / 2.0], stroke);
        }
        _ => {}
    }
}

fn arrow_reference(points: &[Pos2], from_end: bool) -> Option<(Pos2, Pos2, f32)> {
    if points.len() < 2 {
        return None;
    }
    let ordered: Vec<Pos2> = if from_end {
        points.iter().rev().copied().collect()
    } else {
        points.to_vec()
    };
    let tip = ordered[0];
    let total: f32 = ordered.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let mut walked = 0.0;
    for w in ordered.windows(2) {
        walked += (w[1] - w[0]).length();
        if walked >= 6.0 {
            return Some((tip, w[1], total));
        }
    }
    Some((tip, *ordered.last()?, total))
}

pub fn quantized_font(size: f32) -> f32 {
    if size <= 30.0 {
        size.round().max(2.0)
    } else if size <= 80.0 {
        (size / 2.0).round() * 2.0
    } else {
        ((size / 6.0).round() * 6.0).min(240.0)
    }
}

pub fn font_for(family: Option<i64>, size: f32) -> FontId {
    let name = match family.unwrap_or(5) {
        1 => "virgil",
        2 => "liberation-sans",
        3 => "cascadia",
        6 => "nunito",
        7 => "lilita",
        8 => "comic-shanns",
        _ => "excalifont",
    };
    theme::drawing(name, size)
}

pub fn measure_text(
    painter: &Painter,
    text: &str,
    font_size: f64,
    family: Option<i64>,
    line_height: f64,
) -> (f64, f64) {
    let font = font_for(family, font_size as f32);
    let mut width: f32 = 0.0;
    let lines: Vec<&str> = text.split('\n').collect();
    for line in &lines {
        let galley = painter.layout_no_wrap(line.to_string(), font.clone(), Color32::WHITE);
        width = width.max(galley.size().x);
    }
    (width as f64, lines.len() as f64 * font_size * line_height)
}

fn scaled_galley(galley: Arc<Galley>, scale: f32) -> Arc<Galley> {
    if (scale - 1.0).abs() < 1e-4 {
        return galley;
    }
    let mut scaled = (*galley).clone();
    let scale_rect =
        |r: Rect| Rect::from_min_max((r.min.to_vec2() * scale).to_pos2(), (r.max.to_vec2() * scale).to_pos2());
    for placed in &mut scaled.rows {
        placed.pos = (placed.pos.to_vec2() * scale).to_pos2();
        let row = Arc::make_mut(&mut placed.row);
        row.size *= scale;
        row.visuals.mesh_bounds = scale_rect(row.visuals.mesh_bounds);
        for vertex in &mut row.visuals.mesh.vertices {
            vertex.pos = (vertex.pos.to_vec2() * scale).to_pos2();
        }
        for glyph in &mut row.glyphs {
            glyph.pos = (glyph.pos.to_vec2() * scale).to_pos2();
        }
    }
    scaled.rect = scale_rect(scaled.rect);
    scaled.mesh_bounds = scale_rect(scaled.mesh_bounds);
    Arc::new(scaled)
}

fn draw_text(painter: &Painter, element: &Element, ctx: &Context, opacity: f32) {
    let text = element.display_text();
    if text.is_empty() {
        return;
    }
    let camera = &ctx.camera;
    let font_size = element.font_size.unwrap_or(20.0);
    let line_height = element.line_height.unwrap_or(1.25);
    let pixel_size = font_size as f32 * camera.zoom;
    let color = ctx.color(&element.stroke_color, opacity);
    let (cx, cy) = element.center();
    if pixel_size < 2.5 {
        let a = camera.to_screen(element.x, element.y + element.height / 2.0);
        let b = camera.to_screen(element.x + element.width, element.y + element.height / 2.0);
        painter.line_segment([a, b], Stroke::new(1.0, color.gamma_multiply(0.4)));
        return;
    }
    let quantized = quantized_font(pixel_size);
    let font = font_for(element.font_family, quantized);
    let scale = pixel_size / quantized;
    let align = element.text_align.as_deref().unwrap_or("left");
    for (i, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let galley = scaled_galley(painter.layout_no_wrap(line.to_string(), font.clone(), color), scale);
        let line_width = galley.size().x / camera.zoom;
        let x = match align {
            "center" => element.x + (element.width - line_width as f64) / 2.0,
            "right" => element.x + element.width - line_width as f64,
            _ => element.x,
        };
        let box_height = font_size * line_height;
        let glyph_height = (galley.size().y / camera.zoom) as f64;
        let y = element.y + i as f64 * box_height + (box_height - glyph_height) / 2.0;
        let (rx, ry) = if element.angle != 0.0 {
            rotate(x, y, cx, cy, element.angle)
        } else {
            (x, y)
        };
        let pos = camera.to_screen(rx, ry);
        painter.add(TextShape::new(pos, galley, color).with_angle(element.angle as f32));
    }
}

fn draw_image(painter: &Painter, element: &Element, ctx: &Context, textures: &mut dyn Textures, opacity: f32) {
    let corners_scene = {
        let (x1, y1, x2, y2) = element.local_bounds();
        [(x1, y1), (x2, y1), (x2, y2), (x1, y2)]
    };
    let corners = transform(element, &corners_scene, &ctx.camera);
    let texture = element.file().and_then(|id| textures.texture(id));
    let Some((texture, size)) = texture else {
        let fill = ctx.color("#e9ecef", opacity * 0.8);
        painter.add(Shape::convex_polygon(
            corners.clone(),
            fill,
            Stroke::new(1.0, fill.gamma_multiply(1.5)),
        ));
        let center = corners.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2()) / 4.0;
        painter.text(
            center.to_pos2(),
            egui::Align2::CENTER_CENTER,
            sooth_api::icons::IMAGE,
            theme::regular((24.0 * ctx.camera.zoom).clamp(8.0, 48.0)),
            Color32::from_gray(140),
        );
        return;
    };
    let (mut u0, mut v0, mut u1, mut v1) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
    if let Some(crop) = element.crop.as_ref().filter(|c| !c.is_null()) {
        let get = |k: &str| crop.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let natural_width = get("naturalWidth").max(size.x).max(1.0);
        let natural_height = get("naturalHeight").max(size.y).max(1.0);
        u0 = get("x") / natural_width;
        v0 = get("y") / natural_height;
        u1 = (get("x") + get("width")) / natural_width;
        v1 = (get("y") + get("height")) / natural_height;
    }
    if let Some([sx, sy]) = element.scale {
        if sx < 0.0 {
            std::mem::swap(&mut u0, &mut u1);
        }
        if sy < 0.0 {
            std::mem::swap(&mut v0, &mut v1);
        }
    }
    let tint = Color32::WHITE.gamma_multiply(opacity);
    let mut mesh = Mesh::with_texture(texture);
    let uvs = [pos2(u0, v0), pos2(u1, v0), pos2(u1, v1), pos2(u0, v1)];
    for (corner, uv) in corners.iter().zip(uvs) {
        mesh.vertices.push(Vertex {
            pos: *corner,
            uv,
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

pub fn draw_element(painter: &Painter, element: &Element, scene: &Scene, ctx: &Context, textures: &mut dyn Textures) {
    let opacity = (element.opacity as f32 / 100.0).clamp(0.0, 1.0);
    let camera = &ctx.camera;
    let stroke_width = (element.stroke_width as f32 * camera.zoom).max(0.5);
    let stroke = Stroke::new(stroke_width, ctx.color(&element.stroke_color, opacity));
    let background = ctx.color(&scene.background(), 1.0);
    match element.kind.as_str() {
        "rectangle" | "diamond" | "ellipse" | "embeddable" | "iframe" => {
            let polygon = transform(element, &outline(element), camera);
            fill_shape(painter, element, &polygon, ctx, opacity, true);
            rough_stroke(painter, element, &polygon, true, stroke, ctx);
            if matches!(element.kind.as_str(), "embeddable" | "iframe")
                && let Some(link) = element.link.as_deref()
            {
                painter.text(
                    polygon[0] + vec2(8.0, 8.0),
                    egui::Align2::LEFT_TOP,
                    link,
                    theme::regular((12.0 * camera.zoom).clamp(6.0, 24.0)),
                    stroke.color,
                );
            }
        }
        "line" | "arrow" => {
            let path = linear_path(element);
            let screen = transform(element, &path, camera);
            let closed = element.kind == "line"
                && path.len() > 2
                && path
                    .first()
                    .zip(path.last())
                    .is_some_and(|(a, b)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0);
            if closed {
                fill_shape(painter, element, &screen, ctx, opacity, false);
            }
            let rough = element.roughness > 0.0 && path.len() <= 2;
            if rough {
                rough_stroke(painter, element, &screen, false, stroke, ctx);
            } else {
                stroke_polyline(painter, screen.clone(), stroke, &element.stroke_style, false);
            }
            if element.kind == "arrow" {
                let head_stroke = Stroke::new(stroke_width, stroke.color);
                for (head, from_end) in [
                    (element.end_arrowhead.clone().flatten(), true),
                    (element.start_arrowhead.clone().flatten(), false),
                ] {
                    if let Some(head) = head
                        && let Some((tip, from, length)) = arrow_reference(&screen, from_end)
                    {
                        arrowhead(
                            painter,
                            &head,
                            Head {
                                tip,
                                from,
                                segment_length: length,
                            },
                            camera.zoom,
                            head_stroke,
                            background,
                        );
                    }
                }
            }
        }
        "freedraw" => {
            let points = element.points.as_deref().unwrap_or(&[]);
            if points.is_empty() {
                return;
            }
            let step = (points.len() / 4000).max(1);
            let path: Vec<(f64, f64)> = points
                .iter()
                .step_by(step)
                .map(|p| (element.x + p[0], element.y + p[1]))
                .collect();
            let screen = transform(element, &path, camera);
            let pressure = if element.simulate_pressure == Some(false) {
                let pressures = element.pressures.as_deref().unwrap_or(&[]);
                if pressures.is_empty() {
                    0.5
                } else {
                    pressures.iter().sum::<f64>() as f32 / pressures.len() as f32
                }
            } else {
                0.5
            };
            let width = (element.stroke_width as f32 * camera.zoom * (1.4 + 1.6 * pressure)).max(0.8);
            let color = stroke.color;
            if ctx.color(&element.background_color, opacity).a() > 0 && screen.len() > 2 {
                let fill: Vec<Pos2> = screen.iter().step_by((screen.len() / 400).max(1)).copied().collect();
                fill_shape(painter, element, &fill, ctx, opacity, false);
            }
            if screen.len() == 1 {
                painter.circle_filled(screen[0], width / 2.0, color);
            } else {
                painter.add(Shape::Path(PathShape::line(screen, PathStroke::new(width, color))));
            }
        }
        "text" => {
            if element
                .container()
                .and_then(|id| scene.find(id))
                .is_some_and(Element::is_linear)
            {
                let rect = Rect::from_two_pos(
                    camera.to_screen(element.x, element.y),
                    camera.to_screen(element.x + element.width, element.y + element.height),
                )
                .expand(4.0 * camera.zoom);
                painter.rect_filled(rect, 3.0 * camera.zoom, canvas_background(scene, ctx.dark));
            }
            draw_text(painter, element, ctx, opacity)
        }
        "image" => draw_image(painter, element, ctx, textures, opacity),
        "frame" | "magicframe" => {
            let polygon = transform(element, &outline(element), camera);
            let frame_stroke = Stroke::new(1.0, ctx.color("#bbbbbb", opacity));
            stroke_polyline(painter, polygon.clone(), frame_stroke, "solid", true);
            let name = element.name.clone().flatten().unwrap_or_else(|| "Frame".to_string());
            painter.text(
                polygon[0] - vec2(0.0, 4.0),
                egui::Align2::LEFT_BOTTOM,
                name,
                theme::regular((14.0 * camera.zoom).clamp(7.0, 20.0)),
                ctx.color("#868e96", opacity),
            );
        }
        _ => {}
    }
}

pub fn element_screen_rect(element: &Element, camera: &Camera) -> Rect {
    let (x1, y1, x2, y2) = element.rotated_bounds();
    let margin = element.stroke_width.max(1.0) * 2.0 + 30.0;
    Rect::from_two_pos(
        camera.to_screen(x1 - margin, y1 - margin),
        camera.to_screen(x2 + margin, y2 + margin),
    )
}

pub fn draw_scene(painter: &Painter, scene: &Scene, ctx: &Context, textures: &mut dyn Textures) {
    for element in &scene.elements {
        if element.is_deleted || ctx.hidden.contains(&element.id) {
            continue;
        }
        if !element_screen_rect(element, &ctx.camera).intersects(ctx.clip) {
            continue;
        }
        draw_element(painter, element, scene, ctx, textures);
    }
}

pub fn scene_bounds(scene: &Scene) -> Option<(f64, f64, f64, f64)> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for element in scene.elements.iter().filter(|e| !e.is_deleted) {
        let b = element.rotated_bounds();
        bounds = Some(match bounds {
            None => b,
            Some(a) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
        });
    }
    bounds
}

pub fn canvas_background(scene: &Scene, dark: bool) -> Color32 {
    let color = parse_color(&scene.background());
    let color = if color.a() == 0 { Color32::WHITE } else { color };
    if dark { dark_filter(color) } else { color }
}
