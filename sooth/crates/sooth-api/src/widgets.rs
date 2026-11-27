use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    TextEdit, Ui, Vec2, pos2, vec2,
};

use crate::glass;
use crate::icons;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Plain,
    Destructive,
    Tinted,
}

pub struct Button<'a> {
    icon: Option<&'a str>,
    label: &'a str,
    kind: Kind,
    small: bool,
    enabled: bool,
    min_width: f32,
    tint: Option<Color32>,
    icon_color: Option<Color32>,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            icon: None,
            label,
            kind: Kind::Secondary,
            small: false,
            enabled: true,
            min_width: 0.0,
            tint: None,
            icon_color: None,
        }
    }

    pub fn primary(label: &'a str) -> Self {
        Self::new(label).kind(Kind::Primary)
    }

    pub fn plain(label: &'a str) -> Self {
        Self::new(label).kind(Kind::Plain)
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn icon_color(mut self, color: Color32) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn tint(mut self, color: Color32) -> Self {
        self.tint = Some(color);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let palette = Palette::of(ui.ctx());
        let height = if self.small { 24.0 } else { 28.0 };
        let font = if self.small {
            theme::medium(12.0)
        } else {
            theme::medium(13.0)
        };
        let icon_font = FontId::new(if self.small { 13.0 } else { 15.0 }, egui::FontFamily::Proportional);
        let tint = self.tint.unwrap_or(palette.accent);
        let (fill, hover_fill, text_color) = match self.kind {
            Kind::Primary => match self.tint {
                Some(tint) => (tint, tint.gamma_multiply(0.88), Color32::WHITE),
                None => (palette.ink, palette.ink.gamma_multiply(0.82), palette.on_ink),
            },
            Kind::Secondary => (palette.surface, palette.well, palette.text),
            Kind::Plain => (Color32::TRANSPARENT, palette.fill, self.tint.unwrap_or(palette.text)),
            Kind::Destructive => (
                palette.red_soft,
                palette.soft(palette.red).gamma_multiply(1.6),
                palette.red,
            ),
            Kind::Tinted => (palette.soft(tint), palette.soft(tint).gamma_multiply(1.5), tint),
        };
        let label_galley = (!self.label.is_empty()).then(|| {
            ui.painter()
                .layout_no_wrap(self.label.to_string(), font.clone(), text_color)
        });
        let icon_text_color = self.icon_color.unwrap_or(text_color);
        let icon_galley = self.icon.map(|i| {
            ui.painter()
                .layout_no_wrap(i.to_string(), icon_font.clone(), icon_text_color)
        });
        let pad = if self.small { 9.0 } else { 12.0 };
        let gap = if icon_galley.is_some() && label_galley.is_some() {
            6.0
        } else {
            0.0
        };
        let content =
            icon_galley.as_ref().map_or(0.0, |g| g.size().x) + gap + label_galley.as_ref().map_or(0.0, |g| g.size().x);
        let width = if label_galley.is_none() {
            height
        } else {
            (content + pad * 2.0).max(self.min_width)
        };
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        if ui.is_rect_visible(rect) {
            let hovered = self.enabled && response.hovered();
            let pressed = self.enabled && response.is_pointer_button_down_on();
            let mut bg = if hovered || pressed { hover_fill } else { fill };
            if pressed {
                bg = bg.gamma_multiply(0.92);
            }
            let alpha = if self.enabled { 1.0 } else { 0.4 };
            let radius = CornerRadius::same((height / 2.0) as u8);
            if matches!(self.kind, Kind::Secondary | Kind::Primary) && self.enabled {
                ui.painter().add(palette.card_shadow().as_shape(rect, radius));
            }
            ui.painter().rect_filled(rect, radius, bg.gamma_multiply(alpha));
            if matches!(self.kind, Kind::Secondary) {
                ui.painter().rect_stroke(
                    rect,
                    radius,
                    Stroke::new(1.0, palette.rim.gamma_multiply(alpha)),
                    StrokeKind::Inside,
                );
            }
            let mut x = rect.center().x - content / 2.0;
            if let Some(galley) = icon_galley {
                let pos = pos2(x, rect.center().y - galley.size().y / 2.0);
                x += galley.size().x + gap;
                ui.painter().galley(pos, galley, icon_text_color.gamma_multiply(alpha));
            }
            if let Some(galley) = label_galley {
                let pos = pos2(x, rect.center().y - galley.size().y / 2.0);
                ui.painter().galley(pos, galley, text_color.gamma_multiply(alpha));
            }
        }
        if self.enabled {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    }
}

pub fn icon_button(ui: &mut Ui, icon: &str, tooltip: &str) -> Response {
    icon_button_ex(ui, icon, tooltip, 26.0, None)
}

pub fn icon_button_ex(ui: &mut Ui, icon: &str, tooltip: &str, size: f32, color: Option<Color32>) -> Response {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same((size / 2.0) as u8), palette.fill);
        }
        let color = color.unwrap_or(if response.hovered() {
            palette.text
        } else {
            palette.text_secondary
        });
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(size * 0.58),
            color,
        );
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

pub fn round_button(ui: &mut Ui, icon: &str, size: f32, fill: Color32, fg: Color32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if response.hovered() {
            fill.gamma_multiply(0.85)
        } else {
            fill
        };
        ui.painter().circle_filled(rect.center(), size / 2.0, bg);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            theme::icon_fill(size * 0.46),
            fg,
        );
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    let palette = Palette::of(ui.ctx());
    let font = theme::medium(12.5);
    let natural: Vec<f32> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), palette.text)
                .size()
                .x
                + 26.0
        })
        .collect();
    let total: f32 = natural.iter().sum::<f32>() + 6.0;
    let scale = (ui.available_width() / total).min(1.0);
    let widths: Vec<f32> = natural.iter().map(|w| w * scale).collect();
    let height = 28.0;
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, height), Sense::hover());
    let painter = ui.painter_at(rect.expand(4.0));
    painter.rect_filled(rect, 14, palette.well);
    painter.rect_stroke(rect, 16, Stroke::new(1.0, palette.rim), StrokeKind::Inside);
    let selected_index = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let starts: Vec<f32> = widths
        .iter()
        .scan(0.0, |acc, w| {
            let start = *acc;
            *acc += w;
            Some(start)
        })
        .collect();
    let target_x = starts.get(selected_index).copied().unwrap_or(0.0);
    let target_w = widths.get(selected_index).copied().unwrap_or(0.0);
    let animated_x = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with(id).with("seg-x"), target_x, 0.16);
    let animated_w = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with(id).with("seg-w"), target_w, 0.16);
    let thumb = Rect::from_min_size(
        pos2(rect.min.x + 3.0 + animated_x, rect.min.y + 3.0),
        vec2(animated_w, height - 6.0),
    );
    painter.add(palette.card_shadow().as_shape(thumb, 11));
    painter.rect_filled(thumb, 11, palette.selected());
    painter.rect_stroke(thumb, 11, Stroke::new(1.0, palette.rim), StrokeKind::Inside);
    let mut changed = false;
    for (i, (option, label)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.min.x + 3.0 + starts[i], rect.min.y), vec2(widths[i], height));
        let response = ui
            .interact(cell, ui.scope_id().with(id).with(i), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.clicked() && *value != *option {
            *value = *option;
            changed = true;
        }
        let selected = i == selected_index;
        let font = if selected {
            theme::semibold(12.5)
        } else {
            theme::medium(12.5)
        };
        painter.with_clip_rect(cell).text(
            cell.center(),
            Align2::CENTER_CENTER,
            *label,
            font,
            if selected { palette.text } else { palette.text_secondary },
        );
    }
    changed
}

pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let palette = Palette::of(ui.ctx());
    let size = vec2(40.0, 24.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.18);
    let off = palette.fill_strong;
    let bg = Color32::from_rgb(
        (off.r() as f32 + (palette.accent.r() as f32 - off.r() as f32) * t) as u8,
        (off.g() as f32 + (palette.accent.g() as f32 - off.g() as f32) * t) as u8,
        (off.b() as f32 + (palette.accent.b() as f32 - off.b() as f32) * t) as u8,
    );
    let painter = ui.painter();
    let knob_x = rect.left() + 12.0 + t * (rect.width() - 24.0);
    let center = pos2(knob_x, rect.center().y);
    painter.rect_filled(rect, 12, if t > 0.01 { bg } else { off });
    painter.circle_filled(center + vec2(0.0, 1.0), 10.0, Color32::from_black_alpha(30));
    painter.circle_filled(center, 10.0, Color32::WHITE);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn field_frame(ui: &mut Ui, width: f32, focused: bool, add: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let stroke = if focused {
        Stroke::new(1.5, palette.accent.gamma_multiply(0.8))
    } else {
        Stroke::new(1.0, palette.rim)
    };
    ui.painter().rect_filled(rect, 8, palette.surface);
    ui.painter().rect_stroke(rect, 8, stroke, StrokeKind::Inside);
    let inner = rect.shrink2(vec2(9.0, 5.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = 18.0;
    add(&mut child);
}

pub fn text_field(ui: &mut Ui, id: impl egui::AsIdSalt, text: &mut String, hint: &str, width: f32) -> Response {
    let id = ui.scope_id().with(id);
    let focused = ui.memory(|m| m.has_focus(id));
    let mut response = None;
    field_frame(ui, width, focused, |ui| {
        response = Some(
            ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.5))
                    .margin(Margin::ZERO)
                    .desired_width(f32::INFINITY),
            ),
        );
    });
    response.expect("field rendered")
}

pub fn password_field(ui: &mut Ui, id: impl egui::AsIdSalt, text: &mut String, hint: &str, width: f32) -> Response {
    let id = ui.scope_id().with(id);
    let focused = ui.memory(|m| m.has_focus(id));
    let mut response = None;
    field_frame(ui, width, focused, |ui| {
        response = Some(
            ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .password(true)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.5))
                    .margin(Margin::ZERO)
                    .desired_width(f32::INFINITY),
            ),
        );
    });
    response.expect("field rendered")
}

pub fn search_field(ui: &mut Ui, id: impl egui::AsIdSalt, text: &mut String, hint: &str, width: f32) -> Response {
    let palette = Palette::of(ui.ctx());
    let id = ui.scope_id().with(id);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter().rect_filled(rect, 14, palette.surface);
    ui.painter().rect_stroke(
        rect,
        14,
        Stroke::new(
            if focused { 1.5 } else { 1.0 },
            if focused {
                palette.accent.gamma_multiply(0.8)
            } else {
                palette.rim
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().text(
        pos2(rect.min.x + 14.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::MAGNIFYING_GLASS,
        theme::regular(13.0),
        palette.text_secondary,
    );
    let clear_width = if text.is_empty() { 0.0 } else { 22.0 };
    let inner = Rect::from_min_max(
        pos2(rect.min.x + 27.0, rect.min.y + 5.0),
        pos2(rect.max.x - 8.0, rect.max.y - 5.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = 18.0;
    let response = child.add(
        TextEdit::singleline(text)
            .id(id)
            .hint_text(hint)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .font(theme::regular(13.0))
            .desired_width(inner.width() - clear_width),
    );
    if clear_width > 0.0 && icon_button_ex(&mut child, icons::X, "Limpar", 18.0, None).clicked() {
        text.clear();
    }
    response
}

pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), theme::medium(11.0), fg);
    let size = vec2(galley.size().x + 14.0, 19.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 10, bg);
    ui.painter().galley(
        pos2(rect.min.x + 7.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    response
}

pub fn dot(ui: &mut Ui, color: Color32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 2.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

pub fn pulsing_dot(ui: &mut Ui, color: Color32, radius: f32) {
    let time = ui.input(|i| i.time);
    let phase = ((time * 2.0).sin() * 0.5 + 0.5) as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 6.0), Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        radius + 2.5 * phase,
        color.gamma_multiply(0.25 * (1.0 - phase)),
    );
    ui.painter().circle_filled(rect.center(), radius, color);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
}

pub fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = Palette::of(ui.ctx());
    Frame::new()
        .fill(palette.surface)
        .corner_radius(12)
        .stroke(Stroke::new(1.0, palette.rim))
        .shadow(palette.card_shadow())
        .inner_margin(Margin::symmetric(14, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn glass_bar(painter: &egui::Painter, rect: Rect, color: Color32) {
    let radius = (rect.width().min(rect.height()) / 2.0).min(6.0) as u8;
    painter.rect_filled(rect, radius, color);
    glass::sheen(painter, rect, radius, 0.16);
}

pub fn separator(ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, palette.separator));
}

pub fn section_title(ui: &mut Ui, title: &str) {
    let palette = Palette::of(ui.ctx());
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(title)
            .font(theme::medium(13.0))
            .color(palette.text_secondary),
    );
    ui.add_space(4.0);
}

pub fn form_row(ui: &mut Ui, title: &str, detail: &str, control: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui.ctx());
    egui::containers::Sides::new()
        .height(32.0)
        .spacing(16.0)
        .shrink_left()
        .wrap()
        .show(
            ui,
            |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(if detail.is_empty() { 8.0 } else { 6.0 });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .font(theme::regular(13.5))
                                .color(palette.text),
                        )
                        .wrap(),
                    );
                    if !detail.is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(detail)
                                    .font(theme::regular(11.5))
                                    .color(palette.text_secondary),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(6.0);
                });
            },
            control,
        );
}

pub fn truncated(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(8.0));
    painter.layout_job(job)
}

pub fn text_truncated(
    painter: &egui::Painter,
    pos: Pos2,
    align: Align2,
    text: impl ToString,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Rect {
    let galley = truncated(painter, &text.to_string(), font, color, max_width);
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

pub fn level_meter(ui: &mut Ui, level: f32, color: Color32) {
    let palette = Palette::of(ui.ctx());
    let bars = 5;
    let (rect, _) = ui.allocate_exact_size(vec2(bars as f32 * 4.0, 14.0), Sense::hover());
    let normalized = (level.max(1e-4).log10() * 20.0 + 50.0).clamp(0.0, 50.0) / 50.0;
    for i in 0..bars {
        let threshold = (i as f32 + 0.5) / bars as f32;
        let height = 4.0 + 10.0 * (i as f32 + 1.0) / bars as f32;
        let x = rect.min.x + i as f32 * 4.0;
        let bar = Rect::from_min_max(pos2(x, rect.max.y - height), pos2(x + 2.5, rect.max.y));
        let lit = normalized >= threshold;
        ui.painter()
            .rect_filled(bar, 1, if lit { color } else { palette.fill_strong });
    }
}

pub fn waveform(ui: &mut Ui, peaks: Option<&[f32]>, progress: f32, width: f32, height: f32) -> Option<f32> {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let bar_width = 2.0;
    let gap = 1.5;
    let count = ((rect.width() + gap) / (bar_width + gap)).floor().max(1.0) as usize;
    let played = palette.accent;
    let rest = palette.fill_strong.gamma_multiply(if palette.dark { 1.6 } else { 1.8 });
    for i in 0..count {
        let fraction = i as f32 / count as f32;
        let amplitude = match peaks {
            Some(p) if !p.is_empty() => {
                let start = (fraction * p.len() as f32) as usize;
                let end = (((i + 1) as f32 / count as f32) * p.len() as f32).ceil() as usize;
                p[start.min(p.len() - 1)..end.clamp(start + 1, p.len())]
                    .iter()
                    .copied()
                    .fold(0.0, f32::max)
            }
            _ => 0.08,
        };
        let amplitude = amplitude.sqrt().clamp(0.06, 1.0);
        let h = (rect.height() * amplitude).max(2.0);
        let x = rect.min.x + i as f32 * (bar_width + gap);
        let bar = Rect::from_center_size(pos2(x + bar_width / 2.0, rect.center().y), vec2(bar_width, h));
        painter.rect_filled(bar, 1, if fraction <= progress { played } else { rest });
    }
    if let Some(pos) = response.hover_pos() {
        painter.vline(
            pos.x,
            rect.y_range(),
            Stroke::new(1.0, palette.text_secondary.gamma_multiply(0.6)),
        );
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() || response.dragged() {
        response
            .interact_pointer_pos()
            .map(|p| ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0))
    } else {
        None
    }
}

pub fn progress_bar(ui: &mut Ui, fraction: f32, color: Color32, width: f32) {
    let palette = Palette::of(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3, palette.fill_strong);
    let mut filled = rect;
    filled.set_width((rect.width() * fraction.clamp(0.0, 1.0)).max(6.0));
    glass_bar(ui.painter(), filled, color);
}

pub fn empty_state(ui: &mut Ui, icon: &str, title: &str, detail: &str) {
    let palette = Palette::of(ui.ctx());
    ui.vertical_centered(|ui| {
        ui.add_space(36.0);
        ui.label(
            egui::RichText::new(icon)
                .font(theme::regular(34.0))
                .color(palette.text_tertiary),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(title)
                .font(theme::semibold(15.0))
                .color(palette.text_secondary),
        );
        if !detail.is_empty() {
            ui.label(
                egui::RichText::new(detail)
                    .font(theme::regular(12.5))
                    .color(palette.text_tertiary),
            );
        }
        ui.add_space(36.0);
    });
}

pub fn point_in(rect: Rect, pos: Option<Pos2>) -> bool {
    pos.is_some_and(|p| rect.contains(p))
}

pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, destructive: bool) -> bool {
    let palette = Palette::of(ui.ctx());
    let width = ui.available_width().max(190.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 6, palette.fill_strong);
    }
    let color = if destructive { palette.red } else { palette.text };
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        color,
    );
    ui.painter().text(
        pos2(rect.min.x + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(13.0),
        color,
    );
    let clicked = response.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

pub fn icon_tabs(ui: &mut Ui, id: &str, items: &[(&str, &str, bool)], selected: usize) -> Option<usize> {
    let palette = Palette::of(ui.ctx());
    let width = ui.available_width();
    let height = 28.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().rect_filled(rect, 14, palette.fill);
    let count = items.len().max(1) as f32;
    let cell = (width - 6.0) / count;
    let animated = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with(id).with("thumb"), selected as f32, 0.16);
    let thumb = Rect::from_min_size(
        pos2(rect.min.x + 3.0 + animated * cell, rect.min.y + 3.0),
        vec2(cell, height - 6.0),
    );
    ui.painter().add(palette.card_shadow().as_shape(thumb, 11));
    ui.painter().rect_filled(thumb, 11, palette.selected());
    ui.painter()
        .rect_stroke(thumb, 11, Stroke::new(1.0, palette.rim), StrokeKind::Inside);
    let mut clicked = None;
    for (index, (icon, tooltip, dot)) in items.iter().enumerate() {
        let cell_rect = Rect::from_min_size(
            pos2(rect.min.x + 3.0 + index as f32 * cell, rect.min.y + 3.0),
            vec2(cell, height - 6.0),
        );
        let response = ui
            .interact(cell_rect, ui.scope_id().with(id).with(index), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let response = if tooltip.is_empty() {
            response
        } else {
            response.on_hover_text(*tooltip)
        };
        let active = index == selected;
        ui.painter().text(
            cell_rect.center(),
            Align2::CENTER_CENTER,
            *icon,
            if active {
                theme::icon_fill(15.0)
            } else {
                theme::regular(15.0)
            },
            if active {
                palette.accent
            } else if response.hovered() {
                palette.text
            } else {
                palette.text_secondary
            },
        );
        if *dot {
            ui.painter()
                .circle_filled(cell_rect.right_top() + vec2(-10.0, 7.0), 3.0, palette.orange);
        }
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}
