use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{
    Align, Color32, CursorIcon, Event, Frame, Id, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Sense,
    TextEdit, Ui, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::Vault;
use sooth_vault::search::fuzzy_score;

use crate::i18n::t;
use crate::markdown::highlight::{self, mark_matches, match_positions};
use crate::markdown::render::{self, Env};
use crate::media::Media;
use crate::plugins::{HostAction, PluginManager};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Source,
    Reading,
    Split,
}

impl Mode {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "reading" => Mode::Reading,
            "split" => Mode::Split,
            _ => Mode::Source,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CompletionKind {
    Link,
    Tag,
}

struct Completion {
    kind: CompletionKind,
    start: usize,
    end: usize,
    items: std::sync::Arc<Vec<(String, String)>>,
    selected: usize,
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    pub replace: String,
    pub open: bool,
    pub focus: bool,
    current: Option<usize>,
    matches: Vec<usize>,
    matches_key: u64,
    seen_query: String,
}

#[derive(Clone, Copy)]
struct Jump {
    start: usize,
    end: usize,
    line: usize,
}

impl Find {
    fn needle(&self) -> String {
        if self.open {
            self.query.to_lowercase()
        } else {
            String::new()
        }
    }

    fn refresh(&mut self, text: &str) {
        let key = job_key(text, 0.0, self.open, 0.0, &self.query);
        if key == self.matches_key {
            return;
        }
        self.matches_key = key;
        self.matches = match_positions(text, &self.needle());
        if self.current.is_some_and(|i| i >= self.matches.len()) {
            self.current = None;
        }
    }

    fn current_byte(&self) -> Option<usize> {
        self.current.and_then(|i| self.matches.get(i).copied())
    }
}

fn lines_of(text: &str, positions: &[usize]) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut line = 0;
    let mut scanned = 0;
    positions
        .iter()
        .map(|&pos| {
            line += bytes[scanned..pos].iter().filter(|b| **b == b'\n').count();
            scanned = pos;
            line
        })
        .collect()
}

fn chars_of(text: &str, positions: &[usize]) -> Vec<usize> {
    let mut chars = 0;
    let mut scanned = 0;
    positions
        .iter()
        .map(|&pos| {
            chars += text[scanned..pos].chars().count();
            scanned = pos;
            chars
        })
        .collect()
}

fn reading_y(lines: &[(usize, f32)], line: usize) -> Option<f32> {
    if lines.is_empty() {
        return None;
    }
    let pairs: Vec<(f32, f32)> = lines.iter().map(|(l, y)| (*l as f32, *y)).collect();
    Some(interpolate(&pairs, line as f32, true))
}

const MAX_MARKERS: usize = 2000;

fn paint_markers(ui: &Ui, output: &egui::scroll_area::ScrollAreaOutput<()>, ys: &[f32], current: Option<f32>) {
    let content = output.content_size.y;
    if ys.is_empty() || content <= 0.0 {
        return;
    }
    let palette = Palette::of(ui.ctx());
    let rect = output.inner_rect;
    let track = egui::Rect::from_x_y_ranges(rect.right() - 7.0..=rect.right() - 1.0, rect.y_range());
    let scale = (track.height() / content.max(track.height())).min(1.0);
    let place = |y: f32| track.top() + (y * scale).clamp(0.0, track.height() - 2.0);
    let painter = ui.painter_at(rect);
    for &y in ys.iter().take(MAX_MARKERS) {
        let top = place(y);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(track.x_range(), top..=top + 2.0),
            1.0,
            theme::tint(palette.orange, 200),
        );
    }
    if let Some(y) = current {
        let top = place(y);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(track.left() - 2.0..=track.right(), top - 1.0..=top + 3.0),
            1.0,
            palette.accent,
        );
    }
}

pub struct NoteTab {
    pub path: String,
    pub text: String,
    pub saved: String,
    pub edited_at: Option<Instant>,
    pub mode: Mode,
    pub disk_modified: Option<SystemTime>,
    pub scroll_to_line: Option<usize>,
    pub pending_insert: Vec<String>,
    pub title_edit: Option<String>,
    pub find: Find,
    pub focus_editor: bool,
    pub cursor_line: usize,
    completion: Option<Completion>,
    job_cache: (u64, LayoutJob),
    sync: ScrollSync,
    dismissed_completion_at: Option<usize>,
}

#[derive(Default)]
struct Pane {
    offset: f32,
    last: f32,
    max: f32,
    pending: Option<f32>,
    expected: Option<f32>,
}

impl Pane {
    fn record(&mut self, output: &egui::scroll_area::ScrollAreaOutput<()>) {
        self.offset = output.state.clamped_offset().y;
        self.max = (output.content_size.y - output.inner_rect.height()).max(0.0);
    }

    fn moved_by_user(&mut self) -> bool {
        let changed = (self.offset - self.last).abs() > 0.5;
        let ours = self.expected.take().is_some_and(|e| (self.offset - e).abs() <= 1.0);
        self.last = self.offset;
        changed && !ours
    }

    fn follow(&mut self, target: f32) {
        let target = target.clamp(0.0, self.max);
        if (target - self.offset).abs() > 0.5 {
            self.pending = Some(target);
            self.expected = Some(target);
        }
    }
}

#[derive(Default)]
struct ScrollSync {
    reading_lines: Vec<(usize, f32)>,
    pairs: Vec<(f32, f32)>,
    source: Pane,
    reading: Pane,
}

fn interpolate(pairs: &[(f32, f32)], value: f32, forward: bool) -> f32 {
    let key = |pair: &(f32, f32)| if forward { pair.0 } else { pair.1 };
    let other = |pair: &(f32, f32)| if forward { pair.1 } else { pair.0 };
    let index = pairs.partition_point(|pair| key(pair) <= value);
    match (index.checked_sub(1).and_then(|i| pairs.get(i)), pairs.get(index)) {
        (Some(low), Some(high)) => {
            let span = key(high) - key(low);
            let t = if span > 0.0 { (value - key(low)) / span } else { 0.0 };
            other(low) + (other(high) - other(low)) * t
        }
        (Some(low), None) => other(low),
        (None, Some(high)) => other(high),
        (None, None) => value,
    }
}

fn monotonic_pairs(mut pairs: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<(f32, f32)> = Vec::with_capacity(pairs.len());
    for pair in pairs {
        if kept.last().is_none_or(|last| pair.0 > last.0 && pair.1 > last.1) {
            kept.push(pair);
        }
    }
    kept
}

impl ScrollSync {
    fn update(&mut self) {
        let source_moved = self.source.moved_by_user();
        let reading_moved = self.reading.moved_by_user();
        if source_moved {
            let target = if self.source.offset >= self.source.max - 1.0 {
                self.reading.max
            } else {
                interpolate(&self.pairs, self.source.offset, true)
            };
            self.reading.follow(target);
        } else if reading_moved {
            let target = if self.reading.offset >= self.reading.max - 1.0 {
                self.source.max
            } else {
                interpolate(&self.pairs, self.reading.offset, false)
            };
            self.source.follow(target);
        }
    }
}

pub struct Cx<'a> {
    pub vault: &'a Vault,
    pub media: &'a mut Media,
    pub actions: &'a mut Vec<HostAction>,
    pub plugins: &'a mut PluginManager,
    pub font_size: f32,
    pub readable: bool,
    pub split_ratio: f32,
    pub split_sync: bool,
    pub dark: bool,
    pub requests: &'a mut Vec<Request>,
    pub bookmarked: bool,
}

pub enum Request {
    Rename {
        from: String,
        to: String,
    },
    PasteImage {
        note: String,
        image: Arc<egui::ColorImage>,
    },
    DropFiles {
        note: String,
        files: Vec<std::path::PathBuf>,
    },
    Delete(String),
    Bookmark(String),
    History(String),
    Reveal(String),
    ExportPdf(String),
    ToggleReadableWidth,
    ToggleSplitSync,
    SplitRatio(f32),
}

impl NoteTab {
    pub fn new(path: String, text: String, mode: Mode, disk_modified: Option<SystemTime>) -> Self {
        Self {
            path,
            saved: text.clone(),
            text,
            edited_at: None,
            mode,
            disk_modified,
            scroll_to_line: None,
            pending_insert: Vec::new(),
            title_edit: None,
            find: Find::default(),
            focus_editor: false,
            cursor_line: 0,
            completion: None,
            job_cache: (0, LayoutJob::default()),
            sync: ScrollSync::default(),
            dismissed_completion_at: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    pub fn editor_id(&self) -> Id {
        Id::unique(("note-editor", &self.path))
    }

    pub fn toggle_task(&mut self, line: usize) -> bool {
        let mut lines: Vec<String> = self.text.split('\n').map(str::to_string).collect();
        let Some(current) = lines.get_mut(line) else {
            return false;
        };
        let Some(open) = current.find('[') else {
            return false;
        };
        let close = open + 2;
        if current.len() <= close || current.as_bytes()[close] != b']' {
            return false;
        }
        let mark = &current[open + 1..close];
        let replacement = if mark == " " { "x" } else { " " };
        current.replace_range(open + 1..close, replacement);
        self.text = lines.join("\n");
        self.edited_at = Some(Instant::now());
        true
    }

    pub fn reload(&mut self, text: String, modified: Option<SystemTime>) {
        self.text = text.clone();
        self.saved = text;
        self.disk_modified = modified;
        self.edited_at = None;
    }

    fn apply_pending(&mut self, ctx: &egui::Context) {
        if self.pending_insert.is_empty() {
            return;
        }
        let id = self.editor_id();
        let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
        let total = self.text.chars().count();
        let range = state
            .cursor
            .char_range()
            .unwrap_or(CCursorRange::one(CCursor::new(total)));
        let (start, end) = sorted(range);
        let mut cursor = start;
        let mut text = std::mem::take(&mut self.text);
        replace_chars(&mut text, start, end, "");
        for insert in std::mem::take(&mut self.pending_insert) {
            let needs_newline = insert.starts_with("![[") && cursor > 0 && char_at(&text, cursor - 1) != Some('\n');
            let piece = if needs_newline { format!("\n{insert}") } else { insert };
            replace_chars(&mut text, cursor, cursor, &piece);
            cursor += piece.chars().count();
        }
        self.text = text;
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
        state.store(ctx, id);
        self.edited_at = Some(Instant::now());
        self.focus_editor = true;
    }
}

fn sorted(range: CCursorRange) -> (usize, usize) {
    let a = range.primary.index.0;
    let b = range.secondary.index.0;
    (a.min(b), a.max(b))
}

fn byte_of(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

fn char_at(text: &str, char_index: usize) -> Option<char> {
    text.chars().nth(char_index)
}

fn replace_chars(text: &mut String, start: usize, end: usize, with: &str) {
    let a = byte_of(text, start);
    let b = byte_of(text, end);
    text.replace_range(a..b, with);
}

fn line_bounds(text: &str, char_index: usize) -> (usize, usize) {
    let byte = byte_of(text, char_index);
    let start = text[..byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let end = text[byte..].find('\n').map(|p| byte + p).unwrap_or(text.len());
    (text[..start].chars().count(), text[..end].chars().count())
}

fn wrap_selection(text: &mut String, range: (usize, usize), marker: &str) -> (usize, usize) {
    let (start, end) = range;
    let selected: String = text.chars().skip(start).take(end - start).collect();
    let len = marker.chars().count();
    let before: String = text
        .chars()
        .skip(start.saturating_sub(len))
        .take(len.min(start))
        .collect();
    let after: String = text.chars().skip(end).take(len).collect();
    if before == marker && after == marker {
        replace_chars(text, end, end + len, "");
        replace_chars(text, start - len, start, "");
        return (start - len, end - len);
    }
    replace_chars(text, start, end, &format!("{marker}{selected}{marker}"));
    (start + len, end + len)
}

fn toggle_checkbox_line(text: &mut String, char_index: usize) -> usize {
    let (start, end) = line_bounds(text, char_index);
    let line: String = text.chars().skip(start).take(end - start).collect();
    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    let rest = &line[indent.len()..];
    let replaced = if let Some(body) = rest.strip_prefix("- [ ] ") {
        format!("{indent}- [x] {body}")
    } else if let Some(body) = rest.strip_prefix("- [x] ").or_else(|| rest.strip_prefix("- [X] ")) {
        format!("{indent}- {body}")
    } else if let Some(body) = rest.strip_prefix("- ") {
        format!("{indent}- [ ] {body}")
    } else {
        format!("{indent}- [ ] {rest}")
    };
    let delta = replaced.chars().count() as isize - line.chars().count() as isize;
    replace_chars(text, start, end, &replaced);
    (char_index as isize + delta).max(start as isize) as usize
}

fn continue_list(text: &mut String, char_index: usize) -> Option<usize> {
    let (start, _) = line_bounds(text, char_index);
    let line: String = text.chars().skip(start).take(char_index - start).collect();
    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let rest = &line[indent.len()..];
    let (marker, body) = if let Some(body) = rest.strip_prefix("- [ ] ").or_else(|| rest.strip_prefix("- [x] ")) {
        ("- [ ] ".to_string(), body)
    } else if let Some(body) = rest.strip_prefix("- ") {
        ("- ".to_string(), body)
    } else if let Some(body) = rest.strip_prefix("* ") {
        ("* ".to_string(), body)
    } else if let Some(body) = rest.strip_prefix("> ") {
        ("> ".to_string(), body)
    } else {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() || !rest[digits.len()..].starts_with(". ") {
            return None;
        }
        let number: u64 = digits.parse().ok()?;
        (format!("{}. ", number + 1), &rest[digits.len() + 2..])
    };
    if body.trim().is_empty() {
        replace_chars(text, start, char_index, "");
        return Some(start);
    }
    let insert = format!("\n{indent}{marker}");
    replace_chars(text, char_index, char_index, &insert);
    Some(char_index + insert.chars().count())
}

pub fn link_at(text: &str, char_index: usize) -> Option<String> {
    let byte = byte_of(text, char_index);
    let line_start = text[..byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line_end = text[byte..].find('\n').map(|p| byte + p).unwrap_or(text.len());
    let line = &text[line_start..line_end];
    let column = byte - line_start;
    let mut links = Vec::new();
    sooth_vault::parse::links_in_line(line, 0, &mut links);
    if let Some(link) = links.iter().find(|l| column >= l.start && column <= l.end) {
        return Some(format!("{}{}", link.target, link.subpath));
    }
    for m in regex_url().find_iter(line) {
        if column >= m.start() && column <= m.end() {
            return Some(m.as_str().to_string());
        }
    }
    None
}

fn regex_url() -> &'static regex::Regex {
    static URL: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"https?://[^\s<>()\[\]]+").expect("url regex"));
    &URL
}

static COMPLETIONS: crate::memo::SharedCache<Vec<(String, String)>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(crate::memo::TextCache::new(16)));

fn cached_completion_items(
    vault: &Vault,
    kind: CompletionKind,
    query: &str,
    source: &str,
) -> std::sync::Arc<Vec<(String, String)>> {
    crate::memo::cached(
        &COMPLETIONS,
        crate::memo::key_of((kind, query, source, vault.generation, &vault.root)),
        || completion_items(vault, kind, query, source),
    )
}

fn completion_items(vault: &Vault, kind: CompletionKind, query: &str, source: &str) -> Vec<(String, String)> {
    match kind {
        CompletionKind::Link => {
            let (name_query, heading) = match query.split_once('#') {
                Some((n, h)) => (n, Some(h)),
                None => (query, None),
            };
            if let Some(heading) = heading {
                let target = if name_query.is_empty() {
                    Some(source.to_string())
                } else {
                    vault.resolve(name_query, source)
                };
                let Some(target) = target else {
                    return Vec::new();
                };
                let Some(note) = vault.notes.get(&target) else {
                    return Vec::new();
                };
                let mut scored: Vec<(i64, (String, String))> = note
                    .meta
                    .headings
                    .iter()
                    .filter_map(|h| {
                        fuzzy_score(&h.text, heading).map(|score| {
                            (
                                score,
                                (
                                    format!("{} {}", "#".repeat(h.level), h.text),
                                    format!("{name_query}#{}", h.text),
                                ),
                            )
                        })
                    })
                    .collect();
                scored.sort_by_key(|item| std::cmp::Reverse(item.0));
                return scored.into_iter().take(30).map(|(_, item)| item).collect();
            }
            let mut scored: Vec<(i64, (String, String))> = Vec::new();
            for path in vault.files.keys() {
                let display = path.strip_suffix(".md").unwrap_or(path);
                if let Some(score) = fuzzy_score(display, name_query) {
                    let insert = vault.link_text(path, source);
                    let bonus = if path.ends_with(".md") { 30 } else { 0 };
                    scored.push((score + bonus, (display.to_string(), insert)));
                }
            }
            for (path, note) in &vault.notes {
                for alias in &note.meta.aliases {
                    if let Some(score) = fuzzy_score(alias, name_query) {
                        let insert = format!("{}|{alias}", vault.link_text(path, source));
                        scored.push((score, (format!("{alias} → {}", sooth_vault::stem_of(path)), insert)));
                    }
                }
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.0.len().cmp(&b.1.0.len())));
            scored.into_iter().take(40).map(|(_, item)| item).collect()
        }
        CompletionKind::Tag => {
            let mut scored: Vec<(i64, (String, String))> = vault
                .tags()
                .into_iter()
                .filter(|(tag, count)| !(tag == query && *count <= 1))
                .filter_map(|(tag, count)| {
                    fuzzy_score(&tag, query).map(|score| (score + count as i64, (format!("#{tag}  ·  {count}"), tag)))
                })
                .collect();
            scored.sort_by_key(|item| std::cmp::Reverse(item.0));
            scored.into_iter().take(30).map(|(_, item)| item).collect()
        }
    }
}

fn detect_completion(text: &str, cursor: usize) -> Option<(CompletionKind, usize, String)> {
    let byte = byte_of(text, cursor);
    let before = &text[..byte];
    let line_start = before.rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line = &before[line_start..];
    if let Some(open) = line.rfind("[[") {
        let query = &line[open + 2..];
        if !query.contains("]]") && !query.contains('|') && query.len() < 120 {
            let start = text[..line_start + open + 2].chars().count();
            return Some((CompletionKind::Link, start, query.to_string()));
        }
    }
    if let Some(hash) = line.rfind('#') {
        let query = &line[hash + 1..];
        let boundary = hash == 0 || line[..hash].ends_with(|c: char| c.is_whitespace());
        let heading = line.trim_start().starts_with('#') && line[..hash].trim().chars().all(|c| c == '#');
        if boundary
            && !heading
            && !query.is_empty()
            && query
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '/')
        {
            let start = text[..line_start + hash + 1].chars().count();
            return Some((CompletionKind::Tag, start, query.to_string()));
        }
    }
    None
}

fn job_key(text: &str, wrap: f32, dark: bool, size: f32, query: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    wrap.to_bits().hash(&mut hasher);
    dark.hash(&mut hasher);
    size.to_bits().hash(&mut hasher);
    query.hash(&mut hasher);
    hasher.finish()
}

pub fn header(ui: &mut Ui, tab: &mut NoteTab, cx: &mut Cx<'_>) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        let parent = sooth_vault::parent_of(&tab.path);
        if !parent.is_empty() {
            ui.label(
                RichText::new(format!("{} /", parent.replace('/', " / ")))
                    .font(theme::regular(12.5))
                    .color(palette.text_tertiary),
            );
        }
        ui.label(
            RichText::new(sooth_vault::stem_of(&tab.path))
                .font(theme::medium(12.5))
                .color(palette.text_secondary),
        );
        if tab.dirty() {
            widgets::dot(ui, palette.text_tertiary, 3.0);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let menu = widgets::icon_button(ui, icons::DOTS_THREE, t("editor.more_options"));
            egui::Popup::menu(&menu).show(|ui| {
                if widgets::menu_item(
                    ui,
                    icons::BOOKMARK_SIMPLE,
                    if cx.bookmarked {
                        t("editor.unbookmark")
                    } else {
                        t("editor.bookmark")
                    },
                    false,
                ) {
                    cx.requests.push(Request::Bookmark(tab.path.clone()));
                }
                if widgets::menu_item(ui, icons::MAGNIFYING_GLASS, t("editor.find_in_note"), false) {
                    tab.find.open = true;
                    tab.find.focus = true;
                }
                if widgets::menu_item(ui, icons::GIT_COMMIT, t("editor.version_history"), false) {
                    cx.requests.push(Request::History(tab.path.clone()));
                }
                if widgets::menu_item(ui, icons::FILE_PDF, t("editor.export_pdf"), false) {
                    cx.requests.push(Request::ExportPdf(tab.path.clone()));
                }
                if widgets::menu_item(ui, icons::COPY, t("editor.copy_path"), false) {
                    ui.ctx().copy_text(tab.path.clone());
                }
                if widgets::menu_item(ui, icons::LINK_SIMPLE, t("editor.copy_link"), false) {
                    ui.ctx().copy_text(cx.vault.make_link(&tab.path, "", "", "", false));
                }
                if widgets::menu_item(ui, icons::FOLDER_OPEN, t("editor.reveal"), false) {
                    cx.requests.push(Request::Reveal(tab.path.clone()));
                }
                if widgets::menu_item(ui, icons::ARROW_SQUARE_OUT, t("editor.open_external"), false) {
                    crate::media::open_external(&cx.vault.abs(&tab.path));
                }
                ui.separator();
                if widgets::menu_item(ui, icons::TRASH, t("editor.delete_note"), true) {
                    cx.requests.push(Request::Delete(tab.path.clone()));
                }
            });
            ui.add_space(4.0);
            if tab.mode == Mode::Split {
                let (color, tip) = if cx.split_sync {
                    (Some(palette.accent), t("editor.sync_scroll_on"))
                } else {
                    (None, t("editor.sync_scroll_off"))
                };
                if widgets::icon_button_ex(ui, icons::ARROWS_DOWN_UP, tip, 24.0, color).clicked() {
                    cx.requests.push(Request::ToggleSplitSync);
                }
                ui.add_space(4.0);
            }
            if tab.mode == Mode::Reading {
                let (icon, tip) = if cx.readable {
                    (icons::CORNERS_OUT, t("editor.full_width"))
                } else {
                    (icons::CORNERS_IN, t("editor.readable_width"))
                };
                if widgets::icon_button(ui, icon, tip).clicked() {
                    cx.requests.push(Request::ToggleReadableWidth);
                }
                ui.add_space(4.0);
            }
            let mut mode = tab.mode;
            if widgets::segmented(
                ui,
                "note-mode",
                &mut mode,
                &[
                    (Mode::Source, t("editor.mode_edit")),
                    (Mode::Split, t("editor.mode_split")),
                    (Mode::Reading, t("editor.mode_read")),
                ],
            ) {
                tab.mode = mode;
                if mode != Mode::Reading {
                    tab.focus_editor = true;
                }
            }
        });
    });
}

fn inline_title(ui: &mut Ui, tab: &mut NoteTab, cx: &mut Cx<'_>, width: f32) {
    let palette = Palette::of(ui.ctx());
    let id = Id::unique(("inline-title", &tab.path));
    let mut title = tab
        .title_edit
        .clone()
        .unwrap_or_else(|| sooth_vault::stem_of(&tab.path).to_string());
    let response = ui.add(
        TextEdit::singleline(&mut title)
            .id(id)
            .font(theme::bold(cx.font_size * 1.55))
            .text_color(palette.text)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .desired_width(width),
    );
    if response.changed() {
        tab.title_edit = Some(title.clone());
    }
    let submit = response.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) && response.has_focus();
    if submit {
        if let Some(edited) = tab.title_edit.take() {
            let edited = edited.trim().replace(['/', '\\', ':', '|', '#', '^', '[', ']'], "-");
            if !edited.is_empty() && edited != sooth_vault::stem_of(&tab.path) {
                let to = sooth_vault::join(sooth_vault::parent_of(&tab.path), &format!("{edited}.md"));
                cx.requests.push(Request::Rename {
                    from: tab.path.clone(),
                    to,
                });
            }
        }
        if response.has_focus() {
            ui.memory_mut(|m| m.surrender_focus(id));
            tab.focus_editor = true;
        }
    }
    ui.add_space(6.0);
}

fn find_bar(ui: &mut Ui, tab: &mut NoteTab) -> Option<Jump> {
    if !tab.find.open {
        return None;
    }
    tab.find.refresh(&tab.text);
    let previous = tab.find.current_byte();
    let palette = Palette::of(ui.ctx());
    let mut step = None;
    Frame::new()
        .fill(palette.fill)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let search = widgets::search_field(
                    ui,
                    ("find", &tab.path),
                    &mut tab.find.query,
                    t("editor.find_in_note"),
                    220.0,
                );
                if tab.find.focus {
                    search.request_focus();
                    tab.find.focus = false;
                }
                let count = tab.find.matches.len();
                let label = match tab.find.current {
                    Some(index) if count > 0 => format!("{}/{count}", index + 1),
                    _ => format!("{count}"),
                };
                let color = if count == 0 && !tab.find.query.is_empty() {
                    palette.red
                } else {
                    palette.text_secondary
                };
                ui.label(RichText::new(label).font(theme::mono(12.0)).color(color));
                let enter = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let shift = ui.input(|i| i.modifiers.shift);
                if enter {
                    tab.find.focus = true;
                    step = Some(!shift);
                }
                if widgets::icon_button(ui, icons::ARROW_DOWN, t("editor.next_match")).clicked() {
                    step = Some(true);
                }
                if widgets::icon_button(ui, icons::ARROW_UP, t("editor.previous_match")).clicked() {
                    step = Some(false);
                }
                widgets::text_field(
                    ui,
                    ("replace", &tab.path),
                    &mut tab.find.replace,
                    t("editor.replace_with"),
                    160.0,
                );
                if widgets::Button::new(t("editor.replace_all"))
                    .small()
                    .enabled(count > 0)
                    .show(ui)
                    .clicked()
                {
                    let length = tab.find.needle().len();
                    let mut out = String::new();
                    let mut last = 0;
                    for &pos in &tab.find.matches {
                        out.push_str(&tab.text[last..pos]);
                        out.push_str(&tab.find.replace);
                        last = pos + length;
                    }
                    out.push_str(&tab.text[last..]);
                    tab.text = out;
                    tab.edited_at = Some(Instant::now());
                    tab.find.current = None;
                }
                if widgets::icon_button(ui, icons::X, t("editor.close_find")).clicked()
                    || ui.input(|i| i.key_pressed(Key::Escape))
                {
                    tab.find.open = false;
                    tab.find.current = None;
                }
            });
        });
    ui.add_space(6.0);
    tab.find.refresh(&tab.text);
    let typed = tab.find.seen_query != tab.find.query;
    if typed {
        tab.find.seen_query = tab.find.query.clone();
        tab.find.current = None;
    }
    let matches = &tab.find.matches;
    if matches.is_empty() || !(typed || step.is_some()) {
        return None;
    }
    let state = TextEdit::load_state(ui.ctx(), tab.editor_id()).unwrap_or_default();
    let selection = state.cursor.char_range().map(sorted);
    let cursor = |pick: fn((usize, usize)) -> usize| selection.map(|r| byte_of(&tab.text, pick(r))).unwrap_or(0);
    let index = match (tab.find.current, step) {
        (Some(current), Some(true)) => (current + 1) % matches.len(),
        (Some(current), Some(false)) => (current + matches.len() - 1) % matches.len(),
        (None, Some(false)) => {
            let start = cursor(|r| r.0);
            matches.iter().rposition(|p| *p < start).unwrap_or(matches.len() - 1)
        }
        (None, _) | (Some(_), None) => {
            let start = match previous {
                Some(byte) if typed => byte,
                _ if typed => cursor(|r| r.0),
                _ => cursor(|r| r.1),
            };
            matches.iter().position(|p| *p >= start).unwrap_or(0)
        }
    };
    tab.find.current = Some(index);
    let byte = matches[index];
    let start = tab.text[..byte].chars().count();
    let end = start + tab.text[byte..byte + tab.find.needle().len()].chars().count();
    let line = tab.text[..byte].matches('\n').count();
    Some(Jump { start, end, line })
}

pub fn show(ui: &mut Ui, tab: &mut NoteTab, cx: &mut Cx<'_>) {
    tab.apply_pending(ui.ctx());
    header(ui, tab, cx);
    let jump = find_bar(ui, tab);
    let available = ui.available_rect_before_wrap();
    match tab.mode {
        Mode::Source => {
            let rect = available;
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                source_view(ui, tab, cx, jump)
            });
        }
        Mode::Reading => {
            let rect = available;
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                reading_view(ui, tab, cx, jump)
            });
        }
        Mode::Split => {
            let live_id = Id::unique("split-ratio-live");
            let ratio = ui
                .data(|d| d.get_temp::<f32>(live_id))
                .unwrap_or(cx.split_ratio)
                .clamp(SPLIT_MIN, 1.0 - SPLIT_MIN);
            let divider_x = available.min.x + available.width() * ratio;
            let left = egui::Rect::from_min_max(available.min, egui::pos2(divider_x - 6.0, available.max.y));
            let right = egui::Rect::from_min_max(egui::pos2(divider_x + 6.0, available.min.y), available.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                source_view(ui, tab, cx, jump)
            });
            let handle = egui::Rect::from_x_y_ranges(divider_x - 4.0..=divider_x + 4.0, available.y_range());
            let response = ui
                .interact(handle, Id::unique("split-divider"), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            if response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let dragged = ((pointer.x - available.min.x) / available.width()).clamp(SPLIT_MIN, 1.0 - SPLIT_MIN);
                ui.data_mut(|d| d.insert_temp(live_id, dragged));
            }
            if response.drag_stopped() {
                cx.requests.push(Request::SplitRatio(ratio));
                ui.data_mut(|d| d.remove::<f32>(live_id));
            }
            if response.double_clicked() {
                cx.requests.push(Request::SplitRatio(0.5));
            }
            let palette = Palette::of(ui.ctx());
            let active = response.hovered() || response.dragged();
            ui.painter().vline(
                divider_x,
                available.y_range(),
                egui::Stroke::new(
                    if active { 2.0 } else { 1.0 },
                    if active { palette.accent } else { palette.separator },
                ),
            );
            let reading_jump = jump.filter(|_| !cx.split_sync);
            ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
                reading_view(ui, tab, cx, reading_jump)
            });
            if cx.split_sync {
                tab.sync.update();
                if tab.sync.source.pending.is_some() || tab.sync.reading.pending.is_some() {
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    ui.allocate_rect(available, Sense::hover());
}

const SPLIT_MIN: f32 = 0.2;
const READABLE_WIDTH: f32 = 760.0;

fn content_width(ui: &Ui, tab: &NoteTab, cx: &Cx<'_>) -> f32 {
    let available = ui.available_width() - 8.0;
    if cx.readable && tab.mode != Mode::Split {
        available.min(READABLE_WIDTH)
    } else {
        available
    }
}

fn centered_column<R>(ui: &mut Ui, width: f32, top: i8, bottom: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = ((ui.available_width() - width) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(margin);
        ui.vertical(|ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 0,
                    right: 0,
                    top,
                    bottom,
                })
                .show(ui, |ui| {
                    ui.set_width(width);
                    add(ui)
                })
                .inner
        })
        .inner
    })
    .inner
}

fn reading_view(ui: &mut Ui, tab: &mut NoteTab, cx: &mut Cx<'_>, jump: Option<Jump>) {
    let scroll_target = if tab.mode == Mode::Reading {
        tab.scroll_to_line.take()
    } else {
        None
    };
    let mut area = ScrollArea::vertical()
        .id_salt(("reading", &tab.path))
        .auto_shrink([false, false]);
    if let Some(offset) = tab.sync.reading.pending.take() {
        area = area.vertical_scroll_offset(offset);
    }
    let output = area.show(ui, |ui| {
        let content_top = ui.min_rect().min.y;
        let width = content_width(ui, tab, cx);
        centered_column(ui, width, 8, 80, |ui| {
            if tab.mode == Mode::Reading {
                inline_title(ui, tab, cx, width);
            }
            let mut marks = Vec::new();
            let find = tab.find.needle();
            let mut env = Env {
                vault: cx.vault,
                media: cx.media,
                actions: cx.actions,
                plugins: Some(cx.plugins),
                source: &tab.path,
                depth: 0,
                font_size: cx.font_size,
                dark: cx.dark,
                line_marks: Some(&mut marks),
                find: &find,
            };
            let text = tab.text.clone();
            render::render(ui, &text, &mut env, 0);
            if let Some(line) = scroll_target
                && let Some((_, y)) = marks.iter().rev().find(|(l, _)| *l <= line).or(marks.first())
            {
                let rect = egui::Rect::from_min_size(egui::pos2(ui.min_rect().min.x, *y), vec2(10.0, 40.0));
                ui.scroll_to_rect(rect, Some(Align::TOP));
            }
            tab.sync.reading_lines = marks.into_iter().map(|(line, y)| (line, y - content_top)).collect();
            if let Some(jump) = jump
                && let Some(y) = reading_y(&tab.sync.reading_lines, jump.line)
            {
                let rect =
                    egui::Rect::from_min_size(egui::pos2(ui.min_rect().min.x, content_top + y), vec2(10.0, 24.0));
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
        });
    });
    tab.sync.reading.record(&output);
    if tab.find.open && !tab.find.matches.is_empty() {
        let lines = lines_of(&tab.text, &tab.find.matches);
        let place = |line: usize| reading_y(&tab.sync.reading_lines, line).unwrap_or(0.0);
        let ys: Vec<f32> = lines.iter().take(MAX_MARKERS).map(|&l| place(l)).collect();
        let current = tab.find.current.and_then(|i| lines.get(i)).map(|&l| place(l));
        paint_markers(ui, &output, &ys, current);
    }
}

fn source_pairs(
    text: &str,
    reading_lines: &[(usize, f32)],
    result: &egui::text_edit::TextEditOutput,
    content_top: f32,
) -> Vec<(f32, f32)> {
    let mut line_starts = Vec::new();
    let mut chars = 0usize;
    for line in text.split_inclusive('\n') {
        line_starts.push(chars);
        chars += line.chars().count();
    }
    let top = result.galley_pos.y - content_top;
    let mut pairs = vec![(0.0, 0.0)];
    for &(line, reading_y) in reading_lines {
        if let Some(&start) = line_starts.get(line) {
            let source_y = top + result.galley.pos_from_cursor(CCursor::new(start)).min.y;
            pairs.push((source_y, reading_y));
        }
    }
    monotonic_pairs(pairs)
}

fn handle_keys(ui: &mut Ui, tab: &mut NoteTab, id: Id) -> bool {
    let focused = ui.memory(|m| m.has_focus(id));
    if !focused {
        return false;
    }
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let Some(range) = state.cursor.char_range() else {
        return false;
    };
    let (start, end) = sorted(range);
    let mut changed = false;
    let mut new_range = None;
    if let Some(completion) = &mut tab.completion {
        let len = completion.items.len();
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) && len > 0 {
            completion.selected = (completion.selected + 1) % len;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) && len > 0 {
            completion.selected = (completion.selected + len - 1) % len;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            tab.dismissed_completion_at = Some(completion.start);
            tab.completion = None;
            return false;
        }
        let accept =
            ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab));
        if accept
            && let Some(completion) = tab.completion.take()
            && let Some((_, insert)) = completion.items.get(completion.selected)
        {
            let mut text = std::mem::take(&mut tab.text);
            let (suffix, skip) = match completion.kind {
                CompletionKind::Link => {
                    let after: String = text.chars().skip(completion.end).take(2).collect();
                    if after == "]]" {
                        (String::new(), 2)
                    } else {
                        ("]]".to_string(), 0)
                    }
                }
                CompletionKind::Tag => (" ".to_string(), 0),
            };
            let replacement = format!("{insert}{suffix}");
            replace_chars(&mut text, completion.start, completion.end, &replacement);
            let cursor = completion.start + replacement.chars().count() + skip;
            tab.text = text;
            new_range = Some((cursor, cursor));
            changed = true;
        }
    }
    let command = Modifiers::COMMAND;
    if !changed {
        for (key, marker) in [(Key::B, "**"), (Key::I, "*")] {
            if ui.input_mut(|i| i.consume_key(command, key)) {
                let mut text = std::mem::take(&mut tab.text);
                let range = wrap_selection(&mut text, (start, end), marker);
                tab.text = text;
                new_range = Some(range);
                changed = true;
            }
        }
        if ui.input_mut(|i| i.consume_key(command, Key::K)) {
            let selected: String = tab.text.chars().skip(start).take(end - start).collect();
            let insert = format!("[[{selected}]]");
            replace_chars(&mut tab.text, start, end, &insert);
            let cursor = start + 2 + selected.chars().count();
            new_range = Some((cursor, cursor));
            changed = true;
        }
        if ui.input_mut(|i| i.consume_key(command, Key::Enter)) {
            let mut text = std::mem::take(&mut tab.text);
            let cursor = toggle_checkbox_line(&mut text, start);
            tab.text = text;
            new_range = Some((cursor, cursor));
            changed = true;
        }
        if start == end && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            let mut text = std::mem::take(&mut tab.text);
            let cursor = match continue_list(&mut text, start) {
                Some(cursor) => cursor,
                None => {
                    replace_chars(&mut text, start, end, "\n");
                    start + 1
                }
            };
            tab.text = text;
            new_range = Some((cursor, cursor));
            changed = true;
        }
    }
    if let Some((a, b)) = new_range {
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        state.store(ui.ctx(), id);
    }
    if changed {
        tab.edited_at = Some(Instant::now());
    }
    changed
}

fn source_view(ui: &mut Ui, tab: &mut NoteTab, cx: &mut Cx<'_>, jump: Option<Jump>) {
    let palette = Palette::of(ui.ctx());
    let id = tab.editor_id();
    handle_keys(ui, tab, id);
    if let Some(jump) = jump {
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(jump.start),
            CCursor::new(jump.end),
        )));
        state.store(ui.ctx(), id);
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        let events = ui.input(|i| i.events.clone());
        for event in events {
            if let Event::PasteImage(image) = event {
                cx.requests.push(Request::PasteImage {
                    note: tab.path.clone(),
                    image,
                });
            }
        }
    }
    let dropped: Vec<std::path::PathBuf> = ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    });
    let pointer_inside = ui.rect_contains_pointer(ui.max_rect());
    if !dropped.is_empty() && pointer_inside {
        cx.requests.push(Request::DropFiles {
            note: tab.path.clone(),
            files: dropped,
        });
    }
    let font_size = cx.font_size;
    let dark = cx.dark;
    tab.find.refresh(&tab.text);
    let needle = tab.find.needle();
    let match_length = needle.len();
    let current_match = tab.find.current_byte();
    let mut marker_ys = Vec::new();
    let mut current_y = None;
    let scroll_line = if tab.mode != Mode::Reading {
        tab.scroll_to_line.take()
    } else {
        None
    };
    let mut output = None;
    let mut area = ScrollArea::vertical()
        .id_salt(("source", &tab.path))
        .auto_shrink([false, false]);
    if let Some(offset) = tab.sync.source.pending.take() {
        area = area.vertical_scroll_offset(offset);
    }
    let sync = tab.mode == Mode::Split && cx.split_sync;
    let scrolled = area.show(ui, |ui| {
        let content_top = ui.min_rect().min.y;
        let width = content_width(ui, tab, cx);
        centered_column(ui, width, 8, 0, |ui| {
            inline_title(ui, tab, cx, width);
            let cache = &mut tab.job_cache;
            let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, wrap: f32| {
                let text = buffer.as_str();
                let key = job_key(text, wrap, dark, font_size, &format!("{needle}:{current_match:?}"));
                if cache.0 != key {
                    let mut job = highlight::highlight(text, &palette, font_size, wrap);
                    let found = match_positions(text, &needle);
                    let current = current_match.filter(|c| found.binary_search(c).is_ok());
                    mark_matches(&mut job, &found, match_length, current, &palette);
                    *cache = (key, job);
                }
                ui.painter().layout_job(cache.1.clone())
            };
            let min_height = (ui.available_height() - 40.0).max(200.0);
            let edit = TextEdit::multiline(&mut tab.text)
                .id(id)
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(width)
                .min_size(vec2(width, min_height))
                .lock_focus(true)
                .layouter(&mut layouter);
            let result = edit.show(ui);
            let rest = ui.allocate_rect(
                egui::Rect::from_min_size(ui.cursor().min, vec2(width, 200.0)),
                Sense::click(),
            );
            if rest.clicked() {
                let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                let end = tab.text.chars().count();
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(end))));
                state.store(ui.ctx(), id);
                ui.memory_mut(|m| m.request_focus(id));
            }
            if let Some(line) = scroll_line {
                let char_index = tab
                    .text
                    .split_inclusive('\n')
                    .take(line)
                    .map(|l| l.chars().count())
                    .sum::<usize>();
                let pos = result.galley.pos_from_cursor(CCursor::new(char_index));
                let target = pos.translate(result.galley_pos.to_vec2());
                ui.scroll_to_rect(target.expand2(vec2(0.0, 60.0)), Some(Align::Center));
                let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(char_index))));
                state.store(ui.ctx(), id);
            }
            if let Some(jump) = jump {
                let pos = result.galley.pos_from_cursor(CCursor::new(jump.start));
                ui.scroll_to_rect(
                    pos.translate(result.galley_pos.to_vec2()).expand(40.0),
                    Some(Align::Center),
                );
            }
            if !needle.is_empty() {
                if result.response.changed() {
                    tab.find.refresh(&tab.text);
                }
                let matches = &tab.find.matches;
                let top = result.galley_pos.y - content_top;
                let chars = chars_of(&tab.text, matches);
                for (position, char_index) in matches.iter().zip(chars).take(MAX_MARKERS) {
                    let y = top + result.galley.pos_from_cursor(CCursor::new(char_index)).min.y;
                    marker_ys.push(y);
                    if Some(*position) == current_match {
                        current_y = Some(y);
                    }
                }
            }
            if sync {
                tab.sync.pairs = source_pairs(&tab.text, &tab.sync.reading_lines, &result, content_top);
            }
            output = Some(result);
        });
    });
    tab.sync.source.record(&scrolled);
    paint_markers(ui, &scrolled, &marker_ys, current_y);
    let Some(output) = output else {
        return;
    };
    let response = &output.response.response;
    if tab.focus_editor {
        response.request_focus();
        tab.focus_editor = false;
    }
    if response.changed() {
        tab.edited_at = Some(Instant::now());
    }
    let command_held = ui.input(|i| i.modifiers.command);
    if command_held
        && response.hovered()
        && let Some(pointer) = response.hover_pos()
    {
        let cursor = output.galley.cursor_from_pos(pointer - output.galley_pos);
        if link_at(&tab.text, cursor.index.0).is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    if response.clicked()
        && command_held
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let cursor = output.galley.cursor_from_pos(pointer - output.galley_pos);
        if let Some(link) = link_at(&tab.text, cursor.index.0) {
            if link.starts_with("http://") || link.starts_with("https://") {
                cx.actions.push(HostAction::OpenUrl(link));
            } else {
                cx.actions.push(HostAction::OpenLink {
                    link,
                    from: tab.path.clone(),
                    new_tab: ui.input(|i| i.modifiers.shift),
                });
            }
        }
    }
    let Some(range) = output.cursor_range else {
        tab.completion = None;
        return;
    };
    let cursor = range.primary.index.0;
    tab.cursor_line = tab.text.chars().take(cursor).filter(|c| *c == '\n').count();
    if !response.has_focus() {
        tab.completion = None;
        return;
    }
    match detect_completion(&tab.text, cursor) {
        Some((kind, start, query)) if tab.dismissed_completion_at != Some(start) => {
            let items = cached_completion_items(cx.vault, kind, &query, &tab.path);
            let selected = tab
                .completion
                .as_ref()
                .filter(|c| c.start == start && c.kind == kind)
                .map(|c| c.selected.min(items.len().saturating_sub(1)))
                .unwrap_or(0);
            if items.is_empty() {
                tab.completion = None;
            } else {
                tab.completion = Some(Completion {
                    kind,
                    start,
                    end: cursor,
                    items,
                    selected,
                });
            }
        }
        Some(_) => tab.completion = None,
        None => {
            tab.completion = None;
            tab.dismissed_completion_at = None;
        }
    }
    if let Some(completion) = &mut tab.completion {
        let caret = output
            .galley
            .pos_from_cursor(range.primary)
            .translate(output.galley_pos.to_vec2());
        let mut picked = None;
        let screen = ui.ctx().content_rect();
        let above = caret.bottom() + 280.0 > screen.bottom();
        let (anchor, pivot) = if above {
            (caret.left_top() - vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM)
        } else {
            (caret.left_bottom() + vec2(0.0, 4.0), egui::Align2::LEFT_TOP)
        };
        egui::Area::new(Id::unique(("completion", &tab.path)))
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(anchor)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(palette.surface)
                    .corner_radius(10)
                    .stroke(egui::Stroke::new(1.0, palette.separator))
                    .shadow(palette.lift_shadow())
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_width(340.0);
                        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for (index, (label, _)) in completion.items.iter().enumerate() {
                                let selected = index == completion.selected;
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                                if selected || response.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        6,
                                        if selected { palette.accent_soft } else { palette.fill },
                                    );
                                }
                                if selected {
                                    ui.scroll_to_rect(rect, None);
                                }
                                let icon = match completion.kind {
                                    CompletionKind::Link => icons::FILE_TEXT,
                                    CompletionKind::Tag => icons::HASH,
                                };
                                ui.painter().text(
                                    rect.left_center() + vec2(14.0, 0.0),
                                    egui::Align2::CENTER_CENTER,
                                    icon,
                                    theme::regular(13.0),
                                    palette.text_secondary,
                                );
                                let galley = ui.painter().layout(
                                    label.clone(),
                                    theme::regular(13.0),
                                    palette.text,
                                    rect.width() - 36.0,
                                );
                                ui.painter().galley(
                                    egui::pos2(rect.min.x + 28.0, rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    Color32::PLACEHOLDER,
                                );
                                if response.clicked() {
                                    picked = Some(index);
                                }
                            }
                        });
                    });
            });
        if let Some(index) = picked {
            completion.selected = index;
            let insert = completion.items[index].1.clone();
            let (start, end, kind) = (completion.start, completion.end, completion.kind);
            let suffix = if kind == CompletionKind::Link { "]]" } else { " " };
            let replacement = format!("{insert}{suffix}");
            replace_chars(&mut tab.text, start, end, &replacement);
            let cursor = start + replacement.chars().count();
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
            state.store(ui.ctx(), id);
            tab.completion = None;
            tab.edited_at = Some(Instant::now());
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_maps_between_panes() {
        let pairs = monotonic_pairs(vec![(100.0, 300.0), (0.0, 0.0), (150.0, 250.0), (200.0, 500.0)]);
        assert_eq!(pairs, vec![(0.0, 0.0), (100.0, 300.0), (200.0, 500.0)]);
        assert_eq!(interpolate(&pairs, 50.0, true), 150.0);
        assert_eq!(interpolate(&pairs, 400.0, false), 150.0);
        assert_eq!(interpolate(&pairs, 900.0, true), 500.0);
    }

    #[test]
    fn find_locates_matches_by_line_and_char() {
        let text = "ação NOT_FOUND\nsegunda\n| `SOURCE_NOT_FOUND` |\n";
        let matches = match_positions(text, "not_found");
        assert_eq!(matches.len(), 2);
        assert_eq!(lines_of(text, &matches), vec![0, 2]);
        let chars = chars_of(text, &matches);
        assert_eq!(text.chars().skip(chars[1]).take(9).collect::<String>(), "NOT_FOUND");
        assert!(match_positions(text, "").is_empty());
        let marks = [(0, 0.0), (2, 100.0), (6, 300.0)];
        assert_eq!(reading_y(&marks, 4), Some(200.0));
        assert_eq!(reading_y(&[], 4), None);
    }

    #[test]
    fn panes_follow_the_one_the_user_scrolled() {
        let mut sync = ScrollSync {
            pairs: vec![(0.0, 0.0), (100.0, 300.0)],
            ..Default::default()
        };
        sync.source.max = 1000.0;
        sync.reading.max = 1000.0;
        sync.source.offset = 50.0;
        sync.update();
        assert_eq!(sync.reading.pending, Some(150.0));
        sync.reading.pending = None;
        sync.reading.offset = 150.0;
        sync.update();
        assert_eq!(sync.source.pending, None);
        sync.reading.offset = 300.0;
        sync.update();
        assert_eq!(sync.source.pending, Some(100.0));
    }

    #[test]
    fn list_continuation_and_checkbox() {
        let mut text = "- [ ] one".to_string();
        let cursor = continue_list(&mut text, 9).unwrap();
        assert_eq!(text, "- [ ] one\n- [ ] ");
        assert_eq!(cursor, 16);
        let cursor = continue_list(&mut text, cursor).unwrap();
        assert_eq!(text, "- [ ] one\n");
        assert_eq!(cursor, 10);
        let mut numbered = "1. a".to_string();
        continue_list(&mut numbered, 4);
        assert_eq!(numbered, "1. a\n2. ");
        let mut task = "- item".to_string();
        toggle_checkbox_line(&mut task, 3);
        assert_eq!(task, "- [ ] item");
        toggle_checkbox_line(&mut task, 3);
        assert_eq!(task, "- [x] item");
    }

    #[test]
    fn detects_completions_and_links() {
        let text = "see [[Proj";
        let (kind, start, query) = detect_completion(text, text.chars().count()).unwrap();
        assert!(kind == CompletionKind::Link);
        assert_eq!(start, 6);
        assert_eq!(query, "Proj");
        let tag = "hello #wo";
        assert!(matches!(detect_completion(tag, 9), Some((CompletionKind::Tag, 7, _))));
        assert!(detect_completion("# heading", 9).is_none());
        assert_eq!(link_at("a [[Note#H|x]] b", 5).as_deref(), Some("Note#H"));
        let mut wrapped = "word".to_string();
        assert_eq!(wrap_selection(&mut wrapped, (0, 4), "**"), (2, 6));
        assert_eq!(wrapped, "**word**");
        assert_eq!(wrap_selection(&mut wrapped, (2, 6), "**"), (0, 4));
        assert_eq!(wrapped, "word");
    }
}
