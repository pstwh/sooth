use egui::epaint::PathShape;
use egui::{
    Color32, Event, EventFilter, Id, Key, Modifiers, Painter, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use vt100::MouseProtocolMode;

use crate::i18n::tn;
use crate::services::terminal::TerminalSession;

const FONT_SIZE: f32 = 13.5;
const PADDING: egui::Vec2 = egui::Vec2::new(18.0, 14.0);

pub fn terminal_id() -> Id {
    Id::unique("sooth-assistant-terminal")
}

#[derive(Default)]
pub struct TerminalView {
    pub scroll: usize,
    wheel: f32,
    anchor: Option<(u16, u16)>,
    selection: Option<((u16, u16), (u16, u16))>,
}

pub fn metrics(ui: &Ui) -> (f32, f32) {
    let galley = ui
        .painter()
        .layout_no_wrap("MMMMMMMMMM".into(), theme::terminal(FONT_SIZE, false), Color32::WHITE);
    (galley.size().x / 10.0, (FONT_SIZE * 1.42).round())
}

pub fn grid_for(ui: &Ui, rect: Rect) -> (u16, u16) {
    let (cw, lh) = metrics(ui);
    let inner = rect.shrink2(PADDING);
    (
        ((inner.height() / lh).floor() as u16).max(2),
        ((inner.width() / cw).floor() as u16).max(10),
    )
}

fn indexed(index: u8, dark: bool) -> Color32 {
    const LIGHT: [u32; 16] = [
        0x24292f, 0xcf222e, 0x116329, 0x9a6700, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781, 0x57606a, 0xa40e26, 0x1a7f37,
        0x7d4e00, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
    ];
    const DARK: [u32; 16] = [
        0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4, 0x6e7681, 0xffa198, 0x56d364,
        0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xf0f6fc,
    ];
    match index {
        0..=15 => theme::rgb(if dark { DARK } else { LIGHT }[index as usize]),
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (index - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

fn resolve(color: vt100::Color, dark: bool) -> Option<Color32> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(indexed(i, dark)),
        vt100::Color::Rgb(r, g, b) => Some(Color32::from_rgb(r, g, b)),
    }
}

fn luminance(color: Color32) -> f32 {
    let channel = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Color32,
    bold: bool,
    underline: bool,
}

fn to_hsl(color: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (
        color.r() as f32 / 255.0,
        color.g() as f32 / 255.0,
        color.b() as f32 / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    if delta < 1e-6 {
        return (0.0, 0.0, lightness);
    }
    let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    } * 60.0;
    (hue, saturation, lightness)
}

fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> Color32 {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let x = chroma * (1.0 - ((hue / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = lightness - chroma / 2.0;
    let (r, g, b) = match (hue / 60.0) as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let channel = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(channel(r), channel(g), channel(b))
}

fn adapt_background(color: Color32, dark: bool) -> Color32 {
    let (hue, saturation, lightness) = to_hsl(color);
    if !dark && lightness < 0.45 {
        from_hsl(hue, saturation.min(0.55), 1.0 - lightness * 0.4)
    } else if dark && lightness > 0.6 {
        from_hsl(hue, saturation.min(0.45), 0.08 + (1.0 - lightness) * 0.45)
    } else {
        color
    }
}

fn adapt_foreground(color: Color32, behind: Color32, fallback: Color32) -> Color32 {
    if contrast(color, behind) >= 3.0 {
        return color;
    }
    let (hue, saturation, lightness) = to_hsl(color);
    let behind_light = luminance(behind) > 0.4;
    let target = if behind_light {
        lightness.min(0.38) * 0.9
    } else {
        lightness.max(0.62) + (1.0 - lightness.max(0.62)) * 0.3
    };
    let adjusted = from_hsl(hue, saturation, target);
    if contrast(adjusted, behind) >= 3.0 {
        adjusted
    } else {
        fallback
    }
}

fn cell_colors(cell: &vt100::Cell, palette: &Palette) -> (Color32, Option<Color32>) {
    let dark = palette.dark;
    let mut fg_color = cell.fgcolor();
    if cell.bold()
        && let vt100::Color::Idx(i) = fg_color
        && i < 8
    {
        fg_color = vt100::Color::Idx(i + 8);
    }
    let mut fg = resolve(fg_color, dark);
    let mut bg = resolve(cell.bgcolor(), dark).map(|c| adapt_background(c, dark));
    if cell.inverse() {
        let new_bg = fg.unwrap_or(palette.text);
        fg = Some(bg.unwrap_or(palette.surface));
        bg = Some(new_bg);
    }
    let behind = bg.unwrap_or(palette.surface);
    let fallback = if bg.is_none() {
        palette.text
    } else if luminance(behind) > 0.4 {
        Color32::from_rgb(0x1f, 0x23, 0x28)
    } else {
        Color32::WHITE
    };
    let mut fg = adapt_foreground(fg.unwrap_or(palette.text), behind, fallback);
    if cell.dim() {
        fg = fg.lerp_to_gamma(behind, 0.4);
    }
    (fg, bg)
}

fn key_bytes(key: Key, modifiers: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let modifier_code = 1 + u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.ctrl);
    let cursor = |letter: char| -> Vec<u8> {
        if modifier_code > 1 {
            format!("\x1b[1;{modifier_code}{letter}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |code: u8| -> Vec<u8> {
        if modifier_code > 1 {
            format!("\x1b[{code};{modifier_code}~").into_bytes()
        } else {
            format!("\x1b[{code}~").into_bytes()
        }
    };
    let bytes = match key {
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::Delete => tilde(3),
        Key::Insert => tilde(2),
        Key::F1 => b"\x1bOP".to_vec(),
        Key::F2 => b"\x1bOQ".to_vec(),
        Key::F3 => b"\x1bOR".to_vec(),
        Key::F4 => b"\x1bOS".to_vec(),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        Key::Enter => {
            if modifiers.shift || modifiers.alt {
                b"\x1b\r".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        Key::Tab => {
            if modifiers.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        Key::Backspace => {
            if modifiers.ctrl {
                vec![0x17]
            } else if modifiers.alt {
                b"\x1b\x7f".to_vec()
            } else {
                vec![0x7f]
            }
        }
        Key::Escape => vec![0x1b],
        Key::Space if modifiers.ctrl => vec![0],
        Key::OpenBracket if modifiers.ctrl => vec![0x1b],
        Key::Backslash if modifiers.ctrl => vec![0x1c],
        Key::CloseBracket if modifiers.ctrl => vec![0x1d],
        Key::Slash if modifiers.ctrl => vec![0x1f],
        key if modifiers.ctrl && !modifiers.shift => {
            let name = key.name();
            let mut chars = name.chars();
            let letter = chars.next()?;
            if chars.next().is_some() || !letter.is_ascii_alphabetic() {
                return None;
            }
            let control = (letter.to_ascii_uppercase() as u8) - b'A' + 1;
            if modifiers.alt {
                vec![0x1b, control]
            } else {
                vec![control]
            }
        }
        key if modifiers.alt && !modifiers.ctrl => {
            let name = key.name();
            let mut chars = name.chars();
            let letter = chars.next()?;
            if chars.next().is_some() || !letter.is_ascii_alphanumeric() {
                return None;
            }
            let letter = if modifiers.shift {
                letter.to_ascii_uppercase()
            } else {
                letter.to_ascii_lowercase()
            };
            vec![0x1b, letter as u8]
        }
        _ => return None,
    };
    Some(bytes)
}

fn ordered(a: (u16, u16), b: (u16, u16)) -> ((u16, u16), (u16, u16)) {
    if (a.0, a.1) <= (b.0, b.1) { (a, b) } else { (b, a) }
}

fn in_selection(selection: Option<((u16, u16), (u16, u16))>, row: u16, col: u16) -> bool {
    let Some((start, end)) = selection else {
        return false;
    };
    (row, col) >= start && (row, col) <= end
}

pub fn show(ui: &mut Ui, rect: Rect, session: &mut TerminalSession, state: &mut TerminalView) {
    let palette = Palette::of(ui.ctx());
    let id = terminal_id();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    let focused = response.has_focus();
    let (cw, lh) = metrics(ui);
    let inner = Rect::from_min_size(rect.min + PADDING, rect.shrink2(PADDING).size());
    let rows = ((inner.height() / lh).floor() as u16).max(2);
    let cols = ((inner.width() / cw).floor() as u16).max(10);
    session.resize(rows, cols);
    let cell_at = |pos: Pos2| -> (u16, u16) {
        let col = ((pos.x - inner.min.x) / cw).floor().clamp(0.0, cols as f32 - 1.0) as u16;
        let row = ((pos.y - inner.min.y) / lh).floor().clamp(0.0, rows as f32 - 1.0) as u16;
        (row, col)
    };
    let (mouse_mode, alternate, app_cursor) = session
        .parser
        .lock()
        .map(|p| {
            let s = p.screen();
            (s.mouse_protocol_mode(), s.alternate_screen(), s.application_cursor())
        })
        .unwrap_or((MouseProtocolMode::None, false, false));
    if let Some(text) = session.take_clipboard() {
        ui.ctx().copy_text(text);
    }
    if response.drag_started_by(PointerButton::Primary)
        && let Some(pos) = response.interact_pointer_pos()
    {
        state.anchor = Some(cell_at(pos));
        state.selection = None;
    }
    if response.dragged_by(PointerButton::Primary)
        && let (Some(anchor), Some(pos)) = (state.anchor, response.interact_pointer_pos())
    {
        let current = cell_at(pos);
        state.selection = (current != anchor).then(|| ordered(anchor, current));
    }
    if response.clicked() {
        state.selection = None;
    }
    let selection_text = |session: &TerminalSession, selection: Option<((u16, u16), (u16, u16))>| {
        let ((r0, c0), (r1, c1)) = selection?;
        let parser = session.parser.lock().ok()?;
        let text = parser.screen().contents_between(r0, c0, r1, c1 + 1);
        let text: Vec<&str> = text.lines().map(str::trim_end).collect();
        Some(text.join("\n"))
    };
    if response.hovered() {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        state.wheel += delta / lh;
        let lines = state.wheel.trunc() as i32;
        state.wheel -= lines as f32;
        if lines != 0 {
            if mouse_mode != MouseProtocolMode::None {
                let (row, col) = ui.input(|i| i.pointer.hover_pos()).map(cell_at).unwrap_or((0, 0));
                let button = if lines > 0 { 64 } else { 65 };
                for _ in 0..lines.unsigned_abs() {
                    session.write(format!("\x1b[<{button};{};{}M", col + 1, row + 1).as_bytes());
                }
            } else if alternate {
                let arrow = key_bytes(
                    if lines > 0 { Key::ArrowUp } else { Key::ArrowDown },
                    Modifiers::NONE,
                    app_cursor,
                )
                .unwrap_or_default();
                for _ in 0..lines.unsigned_abs() {
                    session.write(&arrow);
                }
            } else {
                state.scroll = (state.scroll as i64 + lines as i64).max(0) as usize;
            }
        }
    }
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let (events, alt) = ui.input(|i| (i.events.clone(), i.modifiers.alt));
        let mut typed = false;
        for event in events {
            match event {
                Event::Text(text) => {
                    if alt {
                        continue;
                    }
                    session.write(text.as_bytes());
                    typed = true;
                }
                Event::Ime(egui::ImeEvent::Commit(text)) => {
                    session.write(text.as_bytes());
                    typed = true;
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if modifiers.ctrl && modifiers.shift && key == Key::C {
                        if let Some(text) = selection_text(session, state.selection) {
                            ui.ctx().copy_text(text);
                        }
                        continue;
                    }
                    if let Some(bytes) = key_bytes(key, modifiers, app_cursor) {
                        session.write(&bytes);
                        typed = true;
                    }
                }
                Event::Copy => match selection_text(session, state.selection) {
                    Some(text) => {
                        ui.ctx().copy_text(text);
                        state.selection = None;
                    }
                    None => {
                        session.write(&[0x03]);
                        typed = true;
                    }
                },
                Event::Cut => {
                    session.write(&[0x18]);
                    typed = true;
                }
                Event::Paste(text) => {
                    session.paste(&text);
                    typed = true;
                }
                Event::PasteImage(_) => {
                    session.write(&[0x16]);
                    typed = true;
                }
                _ => {}
            }
        }
        if typed {
            state.scroll = 0;
            state.selection = None;
        }
    }
    let dropped: Vec<String> = ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_string_lossy().to_string())
            .filter(|p| !p.is_empty())
            .collect()
    });
    if !dropped.is_empty() && ui.rect_contains_pointer(rect) {
        let quoted: Vec<String> = dropped
            .iter()
            .map(|p| if p.contains(' ') { format!("\"{p}\"") } else { p.clone() })
            .collect();
        session.paste(&format!("{} ", quoted.join(" ")));
        response.request_focus();
    }

    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        12,
        palette.surface,
        Stroke::new(
            1.0,
            if focused {
                palette.accent.gamma_multiply(0.35)
            } else {
                palette.rim
            },
        ),
        StrokeKind::Inside,
    );
    let Ok(mut parser) = session.parser.lock() else {
        return;
    };
    parser.screen_mut().set_scrollback(state.scroll);
    let screen = parser.screen();
    state.scroll = screen.scrollback();
    let (screen_rows, screen_cols) = screen.size();
    let selection_fill = palette.accent.gamma_multiply(0.22);
    let mut runs = Runs::default();
    for row in 0..screen_rows.min(rows) {
        let y = inner.min.y + row as f32 * lh;
        let mut col = 0;
        while col < screen_cols.min(cols) {
            let Some(cell) = screen.cell(row, col) else {
                break;
            };
            if cell.is_wide_continuation() {
                col += 1;
                continue;
            }
            let span = if cell.is_wide() { 2 } else { 1 };
            let x = inner.min.x + col as f32 * cw;
            let cell_rect = Rect::from_min_size(pos2(x, y), vec2(cw * span as f32, lh));
            let (fg, bg) = cell_colors(cell, &palette);
            let bg = if in_selection(state.selection, row, col) {
                Some(selection_fill)
            } else {
                bg
            };
            if let Some(bg) = bg {
                painter.rect_filled(cell_rect.expand2(vec2(0.0, 0.5)), 0, bg);
            }
            let style = Style {
                fg,
                bold: cell.bold(),
                underline: cell.underline(),
            };
            let contents = cell.contents();
            let mut chars = contents.chars();
            let first = chars.next().unwrap_or(' ');
            let simple = chars.next().is_none() && (first.is_ascii() || is_plain_glyph(first)) && !is_drawn(first);
            if simple {
                runs.push(&painter, row, col, x, y, style, first, cw, lh);
            } else {
                runs.flush(&painter, cw, lh);
                draw_cell(&painter, contents, cell_rect, style, cw);
            }
            col += span;
        }
        runs.flush(&painter, cw, lh);
    }
    if state.scroll == 0 && !screen.hide_cursor() {
        let (row, col) = screen.cursor_position();
        if row < rows && col < cols {
            let cursor = Rect::from_min_size(
                pos2(inner.min.x + col as f32 * cw, inner.min.y + row as f32 * lh),
                vec2(cw, lh),
            )
            .shrink2(vec2(0.0, 1.5));
            if focused {
                painter.rect_filled(cursor, 2, palette.accent.gamma_multiply(0.28));
                painter.rect_filled(
                    Rect::from_min_size(cursor.min, vec2(2.0, cursor.height())),
                    1,
                    palette.accent,
                );
            } else {
                painter.rect_stroke(cursor, 2, Stroke::new(1.0, palette.text_tertiary), StrokeKind::Inside);
            }
        }
    }
    if state.scroll > 0 {
        let label = tn("terminal.scrolled_up", state.scroll as u64, &[]);
        let galley = painter.layout_no_wrap(label, theme::regular(11.5), palette.on_ink);
        let pill = Rect::from_center_size(
            pos2(rect.center().x, rect.max.y - 22.0),
            galley.size() + vec2(20.0, 10.0),
        );
        painter.rect_filled(pill, 10, palette.ink.gamma_multiply(0.85));
        painter.galley(pill.min + vec2(10.0, 5.0), galley, palette.on_ink);
    }
}

fn is_plain_glyph(c: char) -> bool {
    matches!(
        c,
        '·' | '•' | '…' | '›' | '‹' | '»' | '«' | '’' | '‘' | '“' | '”' | '\u{2013}' | '\u{2014}'
    ) || c.is_alphanumeric() && (c as u32) < 0x250
}

fn is_drawn(c: char) -> bool {
    matches!(c as u32, 0x2500..=0x259F | 0x2800..=0x28FF)
        || matches!(c, '✻' | '✶' | '✢' | '✳' | '✽' | '✺' | '✹' | '⏺' | '⎿' | '✘')
}

#[derive(Default)]
struct Runs {
    text: String,
    style: Option<Style>,
    origin: Pos2,
    row: u16,
    next_col: u16,
}

impl Runs {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, painter: &Painter, row: u16, col: u16, x: f32, y: f32, style: Style, c: char, cw: f32, lh: f32) {
        let continues = self.style == Some(style) && self.row == row && self.next_col == col;
        if !continues {
            self.flush(painter, cw, lh);
            self.style = Some(style);
            self.origin = pos2(x, y);
            self.row = row;
        }
        self.text.push(c);
        self.next_col = col + 1;
    }

    fn flush(&mut self, painter: &Painter, cw: f32, lh: f32) {
        let Some(style) = self.style.take() else {
            self.text.clear();
            return;
        };
        let text = std::mem::take(&mut self.text);
        let trimmed = text.trim_end();
        if trimmed.is_empty() && !style.underline {
            return;
        }
        let galley = painter.layout_no_wrap(trimmed.to_string(), theme::terminal(FONT_SIZE, style.bold), style.fg);
        let y = self.origin.y + (lh - galley.size().y) / 2.0;
        painter.galley(pos2(self.origin.x, y), galley, style.fg);
        if style.underline {
            let width = text.chars().count() as f32 * cw;
            painter.hline(
                self.origin.x..=self.origin.x + width,
                self.origin.y + lh - 3.0,
                Stroke::new(1.0, style.fg),
            );
        }
    }
}

fn draw_cell(painter: &Painter, contents: &str, rect: Rect, style: Style, cw: f32) {
    let c = contents.chars().next().unwrap_or(' ');
    let code = c as u32;
    if (0x2500..=0x257F).contains(&code) && box_drawing(painter, c, rect, style.fg) {
        return;
    }
    if (0x2580..=0x259F).contains(&code) {
        block(painter, c, rect, style.fg);
        return;
    }
    if (0x2800..=0x28FF).contains(&code) {
        braille(painter, code - 0x2800, rect, cw, style.fg);
        return;
    }
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.38;
    match c {
        '⏺' => {
            painter.circle_filled(center, radius * 0.78, style.fg);
            return;
        }
        '✢' | '✳' | '✶' | '✻' | '✽' | '✺' | '✹' => {
            let arms = match c {
                '✢' => 4,
                '✶' => 6,
                _ => 8,
            };
            let stroke = Stroke::new(if style.bold { 1.8 } else { 1.4 }, style.fg);
            for k in 0..arms {
                let angle = k as f32 * std::f32::consts::TAU / arms as f32 - std::f32::consts::FRAC_PI_2;
                let tip = center + vec2(angle.cos(), angle.sin()) * radius;
                painter.line_segment([center, tip], stroke);
            }
            return;
        }
        '⎿' => {
            let stroke = Stroke::new(1.0, style.fg);
            let x = (rect.min.x + rect.width() * 0.35).round() + 0.5;
            let top = rect.min.y + 1.0;
            let corner = (rect.min.y + rect.height() * 0.5).round() + 0.5;
            painter.line_segment([pos2(x, top), pos2(x, corner)], stroke);
            painter.line_segment([pos2(x, corner), pos2(rect.max.x, corner)], stroke);
            return;
        }
        _ => {}
    }
    let shown = if c == '✘' {
        "✗".to_string()
    } else {
        contents.to_string()
    };
    let galley = painter.layout_no_wrap(shown, theme::terminal(FONT_SIZE, style.bold), style.fg);
    let pos = pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(pos, galley, style.fg);
}

const BOX: &str = concat!(
    "010102021010202001010202101020200101020210102020011002100120022000110012002100221100120021002200",
    "100110022001200211101210211011202120221012202220101110122011102120212012102220220111011202110212",
    "012101220221022211011102120112022101210222012202111111121211121221111121212121122211112212212212",
    "122221222221222201010202101020200303303003100130033000130031003313003100330010033001300313103130",
    "3330101330313033031301310333130331013303131331313333xxxxxxxxxxxxxxxxxxxxxxxxxxxx0001100001000010",
    "00022000020000200201102001022010",
);

fn box_weights(c: char) -> Option<[u8; 4]> {
    let index = (c as u32).checked_sub(0x2500)? as usize;
    let entry = BOX.as_bytes().get(index * 4..index * 4 + 4)?;
    if entry.contains(&b'x') {
        return None;
    }
    Some([entry[0] - b'0', entry[1] - b'0', entry[2] - b'0', entry[3] - b'0'])
}

fn box_drawing(painter: &Painter, c: char, rect: Rect, color: Color32) -> bool {
    let thin = 1.0f32;
    let heavy = 2.0f32;
    let cx = (rect.center().x).round();
    let cy = (rect.center().y).round();
    match c {
        '╭' | '╮' | '╯' | '╰' => {
            let (hx, vy) = match c {
                '╭' => (1.0, 1.0),
                '╮' => (-1.0, 1.0),
                '╯' => (-1.0, -1.0),
                _ => (1.0, -1.0),
            };
            let r = rect.width().min(rect.height()) * 0.5;
            let edge_x = if hx > 0.0 { rect.max.x } else { rect.min.x };
            let edge_y = if vy > 0.0 { rect.max.y } else { rect.min.y };
            let x = cx + 0.5;
            let y = cy + 0.5;
            let center = pos2(x + hx * r, y + vy * r);
            let start = (y - center.y).atan2(x + hx * r - center.x);
            let end = (y + vy * r - center.y).atan2(x - center.x);
            let mut delta = end - start;
            if delta > std::f32::consts::PI {
                delta -= std::f32::consts::TAU;
            } else if delta < -std::f32::consts::PI {
                delta += std::f32::consts::TAU;
            }
            let mut points = vec![pos2(edge_x, y)];
            for step in 0..=8 {
                let angle = start + delta * step as f32 / 8.0;
                points.push(center + vec2(angle.cos(), angle.sin()) * r);
            }
            points.push(pos2(x, edge_y));
            painter.add(PathShape::line(points, Stroke::new(thin, color)));
            true
        }
        '╱' | '╲' | '╳' => {
            let stroke = Stroke::new(thin, color);
            if c != '╲' {
                painter.line_segment([rect.left_bottom(), rect.right_top()], stroke);
            }
            if c != '╱' {
                painter.line_segment([rect.left_top(), rect.right_bottom()], stroke);
            }
            true
        }
        _ => {
            let Some([up, right, down, left]) = box_weights(c) else {
                return false;
            };
            let width = |w: u8| if w == 2 { heavy } else { thin };
            let segment = |w: u8, from: Pos2, to: Pos2, vertical: bool| {
                if w == 0 {
                    return;
                }
                let offsets: &[f32] = if w == 3 { &[-1.5, 1.5] } else { &[0.0] };
                for offset in offsets {
                    let t = width(w);
                    let shift = if vertical {
                        vec2(*offset, 0.0)
                    } else {
                        vec2(0.0, *offset)
                    };
                    let a = from + shift;
                    let b = to + shift;
                    let r = Rect::from_two_pos(a, b).expand2(if vertical {
                        vec2(t / 2.0, 0.0)
                    } else {
                        vec2(0.0, t / 2.0)
                    });
                    painter.rect_filled(r, 0, color);
                }
            };
            let pad = heavy / 2.0;
            segment(up, pos2(cx, rect.min.y), pos2(cx, cy + pad), true);
            segment(down, pos2(cx, cy - pad), pos2(cx, rect.max.y), true);
            segment(left, pos2(rect.min.x, cy), pos2(cx + pad, cy), false);
            segment(right, pos2(cx - pad, cy), pos2(rect.max.x, cy), false);
            true
        }
    }
}

fn block(painter: &Painter, c: char, rect: Rect, color: Color32) {
    let (x0, y0, w, h) = (rect.min.x, rect.min.y, rect.width(), rect.height());
    let fill = |x1: f32, y1: f32, x2: f32, y2: f32, color: Color32| {
        painter.rect_filled(
            Rect::from_min_max(pos2(x0 + w * x1, y0 + h * y1), pos2(x0 + w * x2, y0 + h * y2)),
            0,
            color,
        );
    };
    let code = c as u32;
    match code {
        0x2580 => fill(0.0, 0.0, 1.0, 0.5, color),
        0x2581..=0x2588 => fill(0.0, 1.0 - (code - 0x2580) as f32 / 8.0, 1.0, 1.0, color),
        0x2589..=0x258F => fill(0.0, 0.0, (0x2590 - code) as f32 / 8.0, 1.0, color),
        0x2590 => fill(0.5, 0.0, 1.0, 1.0, color),
        0x2591..=0x2593 => fill(0.0, 0.0, 1.0, 1.0, color.gamma_multiply((code - 0x2590) as f32 * 0.25)),
        0x2594 => fill(0.0, 0.0, 1.0, 0.125, color),
        0x2595 => fill(0.875, 0.0, 1.0, 1.0, color),
        _ => {
            let quadrants: u8 = match code {
                0x2596 => 4,
                0x2597 => 8,
                0x2598 => 1,
                0x2599 => 1 | 4 | 8,
                0x259A => 1 | 8,
                0x259B => 1 | 2 | 4,
                0x259C => 1 | 2 | 8,
                0x259D => 2,
                0x259E => 2 | 4,
                _ => 2 | 4 | 8,
            };
            for (bit, (x1, y1)) in [(1u8, (0.0, 0.0)), (2, (0.5, 0.0)), (4, (0.0, 0.5)), (8, (0.5, 0.5))] {
                if quadrants & bit != 0 {
                    fill(x1, y1, x1 + 0.5, y1 + 0.5, color);
                }
            }
        }
    }
}

fn braille(painter: &Painter, bits: u32, rect: Rect, cw: f32, color: Color32) {
    let dots = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)];
    let radius = (cw * 0.11).max(1.0);
    for (index, (col, row)) in dots.iter().enumerate() {
        if bits & (1 << index) != 0 {
            let center = pos2(
                rect.min.x + rect.width() * (0.3 + 0.4 * *col as f32),
                rect.min.y + rect.height() * (0.17 + 0.22 * *row as f32),
            );
            painter.circle_filled(center, radius, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_table_matches_known_characters() {
        assert_eq!(box_weights('─'), Some([0, 1, 0, 1]));
        assert_eq!(box_weights('│'), Some([1, 0, 1, 0]));
        assert_eq!(box_weights('┌'), Some([0, 1, 1, 0]));
        assert_eq!(box_weights('┘'), Some([1, 0, 0, 1]));
        assert_eq!(box_weights('├'), Some([1, 1, 1, 0]));
        assert_eq!(box_weights('┼'), Some([1, 1, 1, 1]));
        assert_eq!(box_weights('╋'), Some([2, 2, 2, 2]));
        assert_eq!(box_weights('═'), Some([0, 3, 0, 3]));
        assert_eq!(box_weights('╔'), Some([0, 3, 3, 0]));
        assert_eq!(box_weights('╬'), Some([3, 3, 3, 3]));
        assert_eq!(box_weights('╭'), None);
        assert_eq!(box_weights('╴'), Some([0, 0, 0, 1]));
        assert_eq!(box_weights('╿'), Some([2, 0, 1, 0]));
        assert_eq!(BOX.len(), 128 * 4);
    }

    #[test]
    fn adapts_dark_backgrounds_to_light_theme() {
        let bar = adapt_background(Color32::from_rgb(0x37, 0x37, 0x37), false);
        assert!(luminance(bar) > 0.7);
        let diff = adapt_background(Color32::from_rgb(0x1d, 0x4d, 0x22), false);
        assert!(luminance(diff) > 0.6 && diff.g() > diff.r());
        let light = Color32::from_rgb(0xdd, 0xf4, 0xdd);
        assert_eq!(adapt_background(light, false), light);
        let pale = adapt_foreground(Color32::from_rgb(0xb0, 0xd0, 0xff), Color32::WHITE, Color32::BLACK);
        assert!(contrast(pale, Color32::WHITE) >= 3.0 && pale.b() > pale.r());
    }

    #[test]
    fn encodes_keys() {
        assert_eq!(key_bytes(Key::A, Modifiers::CTRL, false), Some(vec![1]));
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(
            key_bytes(Key::ArrowLeft, Modifiers::CTRL, false),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(key_bytes(Key::Tab, Modifiers::SHIFT, false), Some(b"\x1b[Z".to_vec()));
        assert_eq!(key_bytes(Key::A, Modifiers::NONE, false), None);
        assert_eq!(key_bytes(Key::Enter, Modifiers::SHIFT, false), Some(b"\x1b\r".to_vec()));
    }
}
