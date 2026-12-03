use std::collections::{HashMap, HashSet, VecDeque};

use egui::{Align2, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::{FileKind, Vault};

use crate::i18n::{t, tf};
use crate::plugins::HostAction;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Note,
    Attachment,
    Tag,
    Unresolved,
}

struct Node {
    id: String,
    label: String,
    kind: NodeKind,
    pos: Vec2,
    vel: Vec2,
    degree: usize,
    pinned: bool,
}

#[derive(Clone, PartialEq)]
pub struct GraphOptions {
    pub attachments: bool,
    pub orphans: bool,
    pub tags: bool,
    pub unresolved: bool,
    pub filter: String,
    pub depth: usize,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            attachments: false,
            orphans: true,
            tags: false,
            unresolved: false,
            filter: String::new(),
            depth: 1,
        }
    }
}

pub struct GraphState {
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
    neighbors: Vec<Vec<usize>>,
    generation: u64,
    built_options: Option<GraphOptions>,
    built_center: Option<String>,
    pub options: GraphOptions,
    offset: Vec2,
    zoom: f32,
    heat: f32,
    dragging: Option<usize>,
    fitted: bool,
    pub local: bool,
}

fn seed_position(id: &str, index: usize) -> Vec2 {
    let hash = id
        .bytes()
        .fold(2166136261u32, |acc, b| (acc ^ b as u32).wrapping_mul(16777619));
    let angle = (hash % 6283) as f32 / 1000.0;
    let radius = 40.0 + (index as f32).sqrt() * 18.0 + (hash % 50) as f32;
    vec2(angle.cos() * radius, angle.sin() * radius)
}

impl GraphState {
    pub fn new(local: bool) -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            neighbors: Vec::new(),
            generation: u64::MAX,
            built_options: None,
            built_center: None,
            options: GraphOptions::default(),
            offset: Vec2::ZERO,
            zoom: if local { 0.8 } else { 1.0 },
            heat: 1.0,
            dragging: None,
            fitted: false,
            local,
        }
    }

    fn rebuild(&mut self, vault: &Vault, center: Option<&str>) {
        let previous: HashMap<String, (Vec2, Vec2)> =
            self.nodes.iter().map(|n| (n.id.clone(), (n.pos, n.vel))).collect();
        let mut ids: Vec<(String, String, NodeKind)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut edges: HashSet<(usize, usize)> = HashSet::new();
        let filter = self.options.filter.to_lowercase();
        let include_path = |path: &str| filter.is_empty() || path.to_lowercase().contains(&filter);
        for path in vault.notes_sorted() {
            if !include_path(path) {
                continue;
            }
            add_node(
                &mut index,
                path.clone(),
                sooth_vault::stem_of(path).to_string(),
                NodeKind::Note,
                &mut ids,
            );
        }
        if self.options.attachments {
            for (path, entry) in &vault.files {
                if entry.kind != FileKind::Note && include_path(path) {
                    add_node(
                        &mut index,
                        path.clone(),
                        sooth_vault::name_of(path).to_string(),
                        NodeKind::Attachment,
                        &mut ids,
                    );
                }
            }
        }
        for path in vault.notes_sorted() {
            let Some(&source) = index.get(path.as_str()) else {
                continue;
            };
            for (link, resolved) in vault.outgoing(path) {
                let target = match resolved {
                    Some(target) => match index.get(&target) {
                        Some(&t) => t,
                        None => continue,
                    },
                    None if self.options.unresolved && !link.target.is_empty() => add_node(
                        &mut index,
                        format!("unresolved:{}", link.target),
                        link.target.clone(),
                        NodeKind::Unresolved,
                        &mut ids,
                    ),
                    None => continue,
                };
                if target != source {
                    edges.insert((source.min(target), source.max(target)));
                }
            }
            if self.options.tags
                && let Some(note) = vault.notes.get(path.as_str())
            {
                for tag in note.meta.tag_names() {
                    let t = add_node(
                        &mut index,
                        format!("tag:{tag}"),
                        format!("#{tag}"),
                        NodeKind::Tag,
                        &mut ids,
                    );
                    edges.insert((source.min(t), source.max(t)));
                }
            }
        }
        let mut neighbors = vec![Vec::new(); ids.len()];
        for (a, b) in &edges {
            neighbors[*a].push(*b);
            neighbors[*b].push(*a);
        }
        let mut keep: Vec<bool> = vec![true; ids.len()];
        if let Some(center) = center.filter(|_| self.local) {
            keep = vec![false; ids.len()];
            if let Some(&start) = index.get(center) {
                let mut queue = VecDeque::from([(start, 0usize)]);
                keep[start] = true;
                while let Some((node, depth)) = queue.pop_front() {
                    if depth >= self.options.depth {
                        continue;
                    }
                    for &next in &neighbors[node] {
                        if !keep[next] {
                            keep[next] = true;
                            queue.push_back((next, depth + 1));
                        }
                    }
                }
            }
        } else if !self.options.orphans {
            for (i, list) in neighbors.iter().enumerate() {
                keep[i] = !list.is_empty();
            }
        }
        let mut remap = vec![usize::MAX; ids.len()];
        let mut nodes = Vec::new();
        for (i, (id, label, kind)) in ids.into_iter().enumerate() {
            if !keep[i] {
                continue;
            }
            remap[i] = nodes.len();
            let (pos, vel) = previous
                .get(&id)
                .copied()
                .unwrap_or_else(|| (seed_position(&id, nodes.len()), Vec2::ZERO));
            nodes.push(Node {
                id,
                label,
                kind,
                pos,
                vel,
                degree: neighbors[i].len(),
                pinned: false,
            });
        }
        self.edges = edges
            .into_iter()
            .filter(|(a, b)| remap[*a] != usize::MAX && remap[*b] != usize::MAX)
            .map(|(a, b)| (remap[a], remap[b]))
            .collect();
        self.neighbors = vec![Vec::new(); nodes.len()];
        for (a, b) in &self.edges {
            self.neighbors[*a].push(*b);
            self.neighbors[*b].push(*a);
        }
        self.nodes = nodes;
        self.heat = 1.0;
        self.generation = vault.generation;
        self.built_options = Some(self.options.clone());
        self.built_center = center.map(str::to_string);
    }

    fn step(&mut self) {
        let count = self.nodes.len();
        if count == 0 {
            return;
        }
        let cell = 140.0;
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            grid.entry(((node.pos.x / cell).floor() as i32, (node.pos.y / cell).floor() as i32))
                .or_default()
                .push(i);
        }
        let mut forces = vec![Vec2::ZERO; count];
        for (i, node) in self.nodes.iter().enumerate() {
            let cx = (node.pos.x / cell).floor() as i32;
            let cy = (node.pos.y / cell).floor() as i32;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(bucket) = grid.get(&(cx + dx, cy + dy)) else {
                        continue;
                    };
                    for &j in bucket {
                        if j == i {
                            continue;
                        }
                        let delta = node.pos - self.nodes[j].pos;
                        let distance_sq = delta.length_sq().max(25.0);
                        forces[i] += delta / distance_sq.sqrt() * (2600.0 / distance_sq);
                    }
                }
            }
            forces[i] -= node.pos * 0.012;
        }
        for &(a, b) in &self.edges {
            let delta = self.nodes[b].pos - self.nodes[a].pos;
            let distance = delta.length().max(1.0);
            let pull = (distance - 70.0) * 0.04;
            let force = delta / distance * pull;
            forces[a] += force;
            forces[b] -= force;
        }
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if node.pinned {
                node.vel = Vec2::ZERO;
                continue;
            }
            node.vel = (node.vel + forces[i] * self.heat) * 0.6;
            let speed = node.vel.length();
            if speed > 30.0 {
                node.vel *= 30.0 / speed;
            }
            node.pos += node.vel;
        }
        self.heat = (self.heat * 0.985).max(0.0);
    }

    fn fit(&mut self, rect: Rect) {
        if self.nodes.is_empty() {
            return;
        }
        let mut min = vec2(f32::MAX, f32::MAX);
        let mut max = vec2(f32::MIN, f32::MIN);
        for node in &self.nodes {
            min = min.min(node.pos);
            max = max.max(node.pos);
        }
        let size = (max - min).max(vec2(80.0, 80.0));
        self.zoom = (rect.width() / size.x).min(rect.height() / size.y).clamp(0.15, 2.0) * 0.85;
        self.offset = -((min + max) / 2.0) * self.zoom;
    }

    pub fn show(&mut self, ui: &mut Ui, vault: &Vault, center: Option<&str>, actions: &mut Vec<HostAction>) {
        let palette = Palette::of(ui.ctx());
        let stale = self.generation != vault.generation
            || self.built_options.as_ref() != Some(&self.options)
            || (self.local && self.built_center.as_deref() != center);
        if stale {
            let refit = self.local && self.built_center.as_deref() != center;
            self.rebuild(vault, center);
            if refit {
                self.fitted = false;
            }
        }
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 12, palette.well);
        if self.heat > 0.01 {
            for _ in 0..if self.fitted { 2 } else { 60 } {
                self.step();
            }
            ui.ctx().request_repaint();
        }
        if !self.fitted && !self.nodes.is_empty() {
            self.fit(rect);
            self.fitted = true;
        }
        let origin = rect.center().to_vec2() + self.offset;
        let to_screen = |p: Vec2, zoom: f32| -> Pos2 { (p * zoom + origin).to_pos2() };
        if response.hovered() {
            let (scroll, zoom_delta, pointer) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = if zoom_delta != 1.0 {
                zoom_delta
            } else {
                (scroll.y * 0.0018).exp()
            };
            if factor != 1.0
                && let Some(pointer) = pointer
            {
                let before = (pointer.to_vec2() - origin) / self.zoom;
                self.zoom = (self.zoom * factor).clamp(0.08, 6.0);
                let after = before * self.zoom + rect.center().to_vec2() + self.offset;
                self.offset += pointer.to_vec2() - after;
            }
        }
        let zoom = self.zoom;
        let pointer = response.hover_pos();
        let hovered = pointer.and_then(|p| {
            self.nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (i, to_screen(n.pos, zoom).distance(p), node_radius(n, zoom)))
                .filter(|(_, d, r)| *d <= r + 4.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _, _)| i)
        });
        if response.drag_started() {
            self.dragging = hovered;
        }
        if response.dragged() {
            match self.dragging {
                Some(i) => {
                    self.nodes[i].pos += response.drag_delta() / zoom;
                    self.nodes[i].pinned = true;
                    self.heat = self.heat.max(0.3);
                }
                None => self.offset += response.drag_delta(),
            }
        }
        if response.drag_stopped()
            && let Some(i) = self.dragging.take()
            && let Some(node) = self.nodes.get_mut(i)
        {
            node.pinned = false;
        }
        let focus = hovered.or(center
            .and_then(|c| self.nodes.iter().position(|n| n.id == c))
            .filter(|_| self.local));
        let highlighted: HashSet<usize> = focus
            .map(|f| {
                let mut set: HashSet<usize> = self.neighbors[f].iter().copied().collect();
                set.insert(f);
                set
            })
            .unwrap_or_default();
        let dim = hovered.is_some();
        for &(a, b) in &self.edges {
            let lit = hovered.is_some_and(|h| h == a || h == b);
            let color = if lit {
                palette.accent.gamma_multiply(0.8)
            } else if dim {
                palette.separator.gamma_multiply(0.5)
            } else {
                palette.separator.gamma_multiply(1.4)
            };
            painter.line_segment(
                [to_screen(self.nodes[a].pos, zoom), to_screen(self.nodes[b].pos, zoom)],
                Stroke::new(if lit { 1.5 } else { 1.0 }, color),
            );
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let pos = to_screen(node.pos, zoom);
            if !rect.expand(40.0).contains(pos) {
                continue;
            }
            let is_center = center == Some(node.id.as_str());
            let base = match node.kind {
                NodeKind::Note => palette.text_secondary,
                NodeKind::Attachment => palette.orange,
                NodeKind::Tag => palette.green,
                NodeKind::Unresolved => palette.text_tertiary,
            };
            let color = if is_center || hovered == Some(i) {
                palette.accent
            } else if dim && !highlighted.contains(&i) {
                base.gamma_multiply(0.35)
            } else {
                base
            };
            let radius = node_radius(node, zoom);
            painter.circle_filled(pos, radius, color);
            let zoom_alpha = ((zoom - 0.9) / 0.5).clamp(0.0, 1.0);
            let forced = highlighted.contains(&i) || is_center || (self.local && self.nodes.len() < 30);
            let alpha = if forced { 1.0 } else { zoom_alpha };
            if alpha > 0.02 {
                let alpha = if dim && !highlighted.contains(&i) {
                    alpha * 0.3
                } else {
                    alpha
                };
                painter.text(
                    pos + vec2(0.0, radius + 3.0),
                    Align2::CENTER_TOP,
                    &node.label,
                    theme::regular((11.0 * zoom.clamp(0.8, 1.4)).min(14.0)),
                    palette.text.gamma_multiply(alpha),
                );
            }
        }
        if let Some(i) = hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if response.clicked() || response.middle_clicked() {
                let node = &self.nodes[i];
                let new_tab = response.middle_clicked() || ui.input(|inp| inp.modifiers.command);
                match node.kind {
                    NodeKind::Note | NodeKind::Attachment => actions.push(HostAction::Open {
                        path: node.id.clone(),
                        new_tab,
                    }),
                    NodeKind::Tag => actions.push(HostAction::OpenTag(node.label.trim_start_matches('#').to_string())),
                    NodeKind::Unresolved => actions.push(HostAction::OpenLink {
                        link: node.label.clone(),
                        from: String::new(),
                        new_tab,
                    }),
                }
            }
        }
        painter.text(
            rect.left_bottom() + vec2(12.0, -10.0),
            Align2::LEFT_BOTTOM,
            tf(
                "graph.stats",
                &[("notes", &self.nodes.len()), ("links", &self.edges.len())],
            ),
            theme::mono(11.0),
            palette.text_tertiary,
        );
        if response.double_clicked() && hovered.is_none() {
            self.fit(rect);
        }
    }

    pub fn controls(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui.ctx());
        let field_width = ui.available_width().min(220.0);
        widgets::search_field(
            ui,
            "graph-filter",
            &mut self.options.filter,
            t("graph.filter_by_path"),
            field_width,
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (value, label) in [
                (&mut self.options.tags, t("graph.tags")),
                (&mut self.options.attachments, t("graph.attachments")),
                (&mut self.options.unresolved, t("graph.unresolved")),
            ] {
                ui.label(
                    RichText::new(label)
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
                widgets::toggle(ui, value);
            }
            if !self.local {
                ui.label(
                    RichText::new(t("graph.orphans"))
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
                widgets::toggle(ui, &mut self.options.orphans);
            } else {
                ui.label(
                    RichText::new(t("graph.depth"))
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
                let mut depth = self.options.depth as f32;
                if ui
                    .add(
                        egui::Slider::new(&mut depth, 1.0..=4.0)
                            .fixed_decimals(0)
                            .step_by(1.0)
                            .show_value(true),
                    )
                    .changed()
                {
                    self.options.depth = depth as usize;
                }
            }
            if widgets::icon_button(ui, icons::CORNERS_OUT, t("graph.fit")).clicked() {
                self.fitted = false;
                self.heat = self.heat.max(0.2);
            }
        });
    }
}

fn add_node(
    index: &mut HashMap<String, usize>,
    id: String,
    label: String,
    kind: NodeKind,
    ids: &mut Vec<(String, String, NodeKind)>,
) -> usize {
    if let Some(i) = index.get(&id) {
        return *i;
    }
    ids.push((id.clone(), label, kind));
    index.insert(id, ids.len() - 1);
    ids.len() - 1
}

fn node_radius(node: &Node, zoom: f32) -> f32 {
    ((3.2 + (node.degree as f32).sqrt() * 1.6) * zoom.sqrt()).clamp(2.0, 18.0)
}
