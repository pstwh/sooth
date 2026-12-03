use std::sync::{Arc, LazyLock, Mutex};

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CursorIcon, FontId, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use regex::Regex;
use sooth_api::theme::{self, Palette};
use sooth_api::{EmbedRequest, icons, widgets};
use sooth_vault::{FileKind, Vault, parse};

use super::{code, mermaid};
use crate::i18n::{t, tf, tn};
use crate::media::Media;
use crate::memo::{TextCache, cached, key_of};
use crate::plugins::{self, HostAction, PluginManager};

pub struct Env<'a> {
    pub vault: &'a Vault,
    pub media: &'a mut Media,
    pub actions: &'a mut Vec<HostAction>,
    pub plugins: Option<&'a mut PluginManager>,
    pub source: &'a str,
    pub depth: usize,
    pub font_size: f32,
    pub dark: bool,
    pub line_marks: Option<&'a mut Vec<(usize, f32)>>,
    pub find: &'a str,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    highlight: bool,
    sup: bool,
}

#[derive(Clone, Debug)]
enum Target {
    Internal { target: String, subpath: String },
    External(String),
}

#[derive(Clone)]
struct Embed {
    target: String,
    subpath: String,
    alias: String,
    url: bool,
}

#[derive(Clone)]
enum Inline {
    Text(String, Style),
    Code(String),
    Link {
        label: Vec<(String, Style)>,
        target: Target,
    },
    Tag(String),
    Break,
    Embed(Embed),
    Math(String),
    FootRef(String),
}

#[derive(Clone)]
struct Item {
    task: Option<bool>,
    blocks: Vec<Block>,
    line: usize,
}

#[derive(Clone)]
enum Block {
    Heading {
        level: usize,
        inlines: Vec<Inline>,
        line: usize,
    },
    Paragraph {
        inlines: Vec<Inline>,
        line: usize,
    },
    Code {
        lang: String,
        text: String,
        line: usize,
    },
    Quote(Vec<Block>),
    Callout {
        kind: String,
        title: Vec<Inline>,
        fold: Option<bool>,
        blocks: Vec<Block>,
        line: usize,
    },
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Table {
        aligns: Vec<Alignment>,
        rows: Vec<Vec<Vec<Inline>>>,
        line: usize,
    },
    Rule,
    Math(String),
    Html(String),
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
}

type Row = Vec<Vec<Inline>>;

enum Container {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Item> },
    Item(Item),
    Footnote { label: String, blocks: Vec<Block> },
}

impl Container {
    fn blocks(&mut self) -> Option<&mut Vec<Block>> {
        match self {
            Container::Root(b) | Container::Quote(b) | Container::Footnote { blocks: b, .. } => Some(b),
            Container::Item(item) => Some(&mut item.blocks),
            Container::List { .. } => None,
        }
    }
}

enum InlineOwner {
    Paragraph(usize),
    Heading(usize, usize),
    Cell,
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|[\s(\[,;])#([\p{L}\p{N}_/\-]*[\p{L}_/\-][\p{L}\p{N}_/\-]*)").expect("tag regex"));
static BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s\^[A-Za-z0-9\-]+\s*$").expect("block id regex"));
static CALLOUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[!([A-Za-z0-9_\-]+)\]([+-]?)\s*(.*)$").expect("callout regex"));

struct Builder {
    stack: Vec<Container>,
    inlines: Vec<Inline>,
    owner: Option<InlineOwner>,
    style: Style,
    link: Option<(Target, Vec<(String, Style)>)>,
    image: Option<(Embed, String)>,
    code: Option<(String, String)>,
    table: Option<(Vec<Alignment>, Vec<Row>)>,
    row: Row,
    pending_task: Option<bool>,
    html: Option<String>,
    line_starts: Vec<usize>,
    line_offset: usize,
    block_line: usize,
}

impl Builder {
    fn line_of(&self, offset: usize) -> usize {
        let index = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        index + self.line_offset
    }

    fn current_blocks(&mut self) -> &mut Vec<Block> {
        let index = self
            .stack
            .iter()
            .rposition(|c| !matches!(c, Container::List { .. }))
            .unwrap_or(0);
        self.stack[index].blocks().expect("block container")
    }

    fn ensure_paragraph(&mut self, line: usize) {
        if self.owner.is_none() {
            self.owner = Some(InlineOwner::Paragraph(line));
        }
    }

    fn flush(&mut self) {
        let Some(owner) = self.owner.take() else {
            return;
        };
        let mut inlines = std::mem::take(&mut self.inlines);
        strip_block_id(&mut inlines);
        match owner {
            InlineOwner::Paragraph(line) => {
                if !inlines.is_empty() {
                    self.current_blocks().push(Block::Paragraph { inlines, line });
                }
            }
            InlineOwner::Heading(level, line) => {
                self.current_blocks().push(Block::Heading { level, inlines, line });
            }
            InlineOwner::Cell => {
                self.row.push(inlines);
            }
        }
    }

    fn push_inline(&mut self, inline: Inline, line: usize) {
        if let Some((_, label)) = &mut self.link {
            match inline {
                Inline::Text(t, s) => label.push((t, s)),
                Inline::Code(t) => label.push((t, Style::default())),
                _ => {}
            }
            return;
        }
        if let Some((_, alt)) = &mut self.image {
            if let Inline::Text(t, _) = inline {
                alt.push_str(&t);
            }
            return;
        }
        self.ensure_paragraph(line);
        self.inlines.push(inline);
    }

    fn push_text(&mut self, text: &str, line: usize) {
        if self.link.is_some() || self.image.is_some() {
            self.push_inline(Inline::Text(text.to_string(), self.style), line);
            return;
        }
        let mut rest = text;
        while !rest.is_empty() {
            match rest.find("==") {
                Some(pos) => {
                    self.push_tagged(&rest[..pos], line);
                    self.style.highlight = !self.style.highlight;
                    rest = &rest[pos + 2..];
                }
                None => {
                    self.push_tagged(rest, line);
                    break;
                }
            }
        }
    }

    fn push_tagged(&mut self, text: &str, line: usize) {
        if text.is_empty() {
            return;
        }
        let mut last = 0;
        for captures in TAG.captures_iter(text) {
            let whole = captures.get(0).expect("match");
            let prefix = captures.get(1).expect("prefix");
            let name = captures.get(2).expect("name");
            if prefix.end() > last {
                self.push_inline(Inline::Text(text[last..prefix.end()].to_string(), self.style), line);
            }
            self.push_inline(Inline::Tag(name.as_str().to_string()), line);
            last = whole.end();
        }
        if last < text.len() {
            self.push_inline(Inline::Text(text[last..].to_string(), self.style), line);
        }
    }

    fn close_container(&mut self) {
        self.flush();
        let Some(container) = self.stack.pop() else {
            return;
        };
        let block = match container {
            Container::Quote(blocks) => Some(make_quote(blocks)),
            Container::List { start, items } => Some(Block::List { start, items }),
            Container::Item(item) => {
                if let Some(Container::List { items, .. }) = self.stack.last_mut() {
                    items.push(item);
                }
                None
            }
            Container::Footnote { label, blocks } => Some(Block::Footnote { label, blocks }),
            Container::Root(blocks) => {
                self.stack.push(Container::Root(blocks));
                None
            }
        };
        if let Some(block) = block {
            self.current_blocks().push(block);
        }
    }
}

fn strip_block_id(inlines: &mut [Inline]) {
    if let Some(Inline::Text(text, _)) = inlines.last_mut()
        && let Some(found) = BLOCK_ID.find(text)
    {
        text.truncate(found.start());
    }
}

fn make_quote(mut blocks: Vec<Block>) -> Block {
    let Some(Block::Paragraph { inlines, line }) = blocks.first().cloned() else {
        return Block::Quote(blocks);
    };
    let first_text = match inlines.first() {
        Some(Inline::Text(t, _)) => t.clone(),
        _ => return Block::Quote(blocks),
    };
    let mut head = first_text.clone();
    let mut rest_inlines: Vec<Inline> = Vec::new();
    let mut title_inlines: Vec<Inline> = Vec::new();
    let mut in_title = true;
    for (index, inline) in inlines.iter().enumerate() {
        if index == 0 {
            continue;
        }
        if in_title {
            if matches!(inline, Inline::Break) {
                in_title = false;
                continue;
            }
            if let Inline::Text(t, _) = inline {
                if let Some(pos) = t.find('\n') {
                    head.push_str(&t[..pos]);
                    in_title = false;
                    rest_inlines.push(Inline::Text(t[pos + 1..].to_string(), Style::default()));
                    continue;
                }
                head.push_str(t);
                continue;
            }
            title_inlines.push(inline.clone());
        } else {
            rest_inlines.push(inline.clone());
        }
    }
    let first_line = head.lines().next().unwrap_or("").to_string();
    let Some(captures) = CALLOUT.captures(first_line.trim()) else {
        return Block::Quote(blocks);
    };
    let kind = captures[1].to_lowercase();
    let fold = match &captures[2] {
        "-" => Some(false),
        "+" => Some(true),
        _ => None,
    };
    let mut title = Vec::new();
    let title_text = captures[3].to_string();
    if !title_text.is_empty() {
        title.push(Inline::Text(title_text, Style::default()));
    }
    title.extend(title_inlines);
    if title.is_empty() {
        let mut chars = kind.chars();
        let pretty = chars
            .next()
            .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
            .unwrap_or_default();
        title.push(Inline::Text(pretty, Style::default()));
    }
    let remainder_head = head.lines().skip(1).collect::<Vec<_>>().join("\n");
    let mut body_inlines = Vec::new();
    if !remainder_head.trim().is_empty() {
        body_inlines.push(Inline::Text(remainder_head, Style::default()));
    }
    body_inlines.extend(rest_inlines);
    blocks.remove(0);
    if body_inlines
        .iter()
        .any(|i| !matches!(i, Inline::Text(t, _) if t.trim().is_empty()))
    {
        blocks.insert(
            0,
            Block::Paragraph {
                inlines: body_inlines,
                line: line + 1,
            },
        );
    }
    Block::Callout {
        kind,
        title,
        fold,
        blocks,
        line,
    }
}

fn mask_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    let mut in_comment = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !in_comment {
            if let Some(f) = &fence {
                if trimmed.starts_with(f.as_str()) {
                    fence = None;
                }
                out.push_str(line);
                continue;
            }
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fence = Some(trimmed[..3].to_string());
                out.push_str(line);
                continue;
            }
        }
        let bytes = line.as_bytes();
        let mut in_code = false;
        let mut chars = line.char_indices();
        while let Some((i, c)) = chars.next() {
            if c == '`' && !in_comment {
                in_code = !in_code;
            }
            if !in_code && c == '%' && i + 1 < bytes.len() && bytes[i + 1] == b'%' {
                chars.next();
                in_comment = !in_comment;
                out.push_str("  ");
                continue;
            }
            if in_comment && c != '\n' {
                out.push(' ');
            } else {
                out.push(c);
            }
        }
    }
    out
}

static BLOCKS: LazyLock<Mutex<TextCache<Vec<Block>>>> = LazyLock::new(|| Mutex::new(TextCache::new(256)));
static QUERIES: LazyLock<Mutex<TextCache<Vec<sooth_vault::search::SearchHit>>>> =
    LazyLock::new(|| Mutex::new(TextCache::new(32)));
static FRONTMATTER: LazyLock<Mutex<TextCache<Option<serde_json::Value>>>> =
    LazyLock::new(|| Mutex::new(TextCache::new(64)));

fn build_cached(text: &str, line_offset: usize) -> Arc<Vec<Block>> {
    cached(&BLOCKS, key_of((text, line_offset)), || build(text, line_offset))
}

fn build(text: &str, line_offset: usize) -> Vec<Block> {
    let masked = mask_comments(text);
    let mut line_starts = vec![0];
    for (i, b) in masked.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let mut builder = Builder {
        stack: vec![Container::Root(Vec::new())],
        inlines: Vec::new(),
        owner: None,
        style: Style::default(),
        link: None,
        image: None,
        code: None,
        table: None,
        row: Vec::new(),
        pending_task: None,
        html: None,
        line_starts,
        line_offset,
        block_line: 0,
    };
    for (event, range) in Parser::new_ext(&masked, options).into_offset_iter() {
        let line = builder.line_of(range.start);
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    builder.flush();
                    builder.owner = Some(InlineOwner::Paragraph(line));
                    builder.style = Style::default();
                }
                Tag::Heading { level, .. } => {
                    builder.flush();
                    let level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    builder.owner = Some(InlineOwner::Heading(level, line));
                    builder.style = Style::default();
                }
                Tag::BlockQuote(_) => {
                    builder.flush();
                    builder.stack.push(Container::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    builder.flush();
                    let lang = match kind {
                        CodeBlockKind::Fenced(lang) => lang.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    builder.code = Some((lang, String::new()));
                    builder.block_line = line;
                }
                Tag::HtmlBlock => {
                    builder.flush();
                    builder.html = Some(String::new());
                }
                Tag::List(start) => {
                    builder.flush();
                    builder.stack.push(Container::List {
                        start,
                        items: Vec::new(),
                    });
                }
                Tag::Item => {
                    builder.flush();
                    builder.stack.push(Container::Item(Item {
                        task: None,
                        blocks: Vec::new(),
                        line,
                    }));
                }
                Tag::FootnoteDefinition(label) => {
                    builder.flush();
                    builder.stack.push(Container::Footnote {
                        label: label.to_string(),
                        blocks: Vec::new(),
                    });
                }
                Tag::Table(aligns) => {
                    builder.flush();
                    builder.table = Some((aligns, Vec::new()));
                    builder.block_line = line;
                }
                Tag::TableHead | Tag::TableRow => {
                    builder.row = Vec::new();
                }
                Tag::TableCell => {
                    builder.owner = Some(InlineOwner::Cell);
                    builder.style = Style::default();
                }
                Tag::Emphasis => builder.style.italic = true,
                Tag::Strong => builder.style.bold = true,
                Tag::Strikethrough => builder.style.strike = true,
                Tag::Superscript => builder.style.sup = true,
                Tag::Subscript => {}
                Tag::Link {
                    link_type, dest_url, ..
                } => {
                    let dest = dest_url.to_string();
                    let target = match link_type {
                        LinkType::WikiLink { .. } => {
                            let (target, subpath, _) = parse::parse_link_target(&dest);
                            Target::Internal { target, subpath }
                        }
                        LinkType::Email => Target::External(format!("mailto:{dest}")),
                        _ if parse::is_external(&dest) => Target::External(dest),
                        _ => {
                            let decoded = parse::percent_decode(&dest);
                            match decoded.find('#') {
                                Some(pos) => Target::Internal {
                                    target: decoded[..pos].to_string(),
                                    subpath: decoded[pos..].to_string(),
                                },
                                None => Target::Internal {
                                    target: decoded,
                                    subpath: String::new(),
                                },
                            }
                        }
                    };
                    builder.ensure_paragraph(line);
                    builder.link = Some((target, Vec::new()));
                }
                Tag::Image {
                    link_type, dest_url, ..
                } => {
                    let dest = dest_url.to_string();
                    let embed = match link_type {
                        LinkType::WikiLink { .. } => {
                            let (target, subpath, _) = parse::parse_link_target(&dest);
                            Embed {
                                target,
                                subpath,
                                alias: String::new(),
                                url: false,
                            }
                        }
                        _ if parse::is_external(&dest) => Embed {
                            target: dest,
                            subpath: String::new(),
                            alias: String::new(),
                            url: true,
                        },
                        _ => {
                            let decoded = parse::percent_decode(&dest);
                            let (target, subpath) = match decoded.find('#') {
                                Some(pos) => (decoded[..pos].to_string(), decoded[pos..].to_string()),
                                None => (decoded, String::new()),
                            };
                            Embed {
                                target,
                                subpath,
                                alias: String::new(),
                                url: false,
                            }
                        }
                    };
                    builder.ensure_paragraph(line);
                    builder.image = Some((embed, String::new()));
                }
                Tag::MetadataBlock(_)
                | Tag::DefinitionList
                | Tag::DefinitionListTitle
                | Tag::DefinitionListDefinition => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => builder.flush(),
                TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::FootnoteDefinition => {
                    builder.close_container()
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = builder.code.take() {
                        let line = builder.block_line;
                        builder.current_blocks().push(Block::Code { lang, text, line });
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(html) = builder.html.take() {
                        builder.current_blocks().push(Block::Html(html));
                    }
                }
                TagEnd::TableCell => builder.flush(),
                TagEnd::TableHead | TagEnd::TableRow => {
                    let row = std::mem::take(&mut builder.row);
                    if let Some((_, rows)) = &mut builder.table {
                        rows.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some((aligns, rows)) = builder.table.take() {
                        let line = builder.block_line;
                        builder.current_blocks().push(Block::Table { aligns, rows, line });
                    }
                }
                TagEnd::Emphasis => builder.style.italic = false,
                TagEnd::Strong => builder.style.bold = false,
                TagEnd::Strikethrough => builder.style.strike = false,
                TagEnd::Superscript => builder.style.sup = false,
                TagEnd::Link => {
                    if let Some((target, label)) = builder.link.take() {
                        builder.push_inline(Inline::Link { label, target }, line);
                    }
                }
                TagEnd::Image => {
                    if let Some((mut embed, alt)) = builder.image.take() {
                        embed.alias = alt;
                        builder.push_inline(Inline::Embed(embed), line);
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, code)) = &mut builder.code {
                    code.push_str(&text);
                } else if let Some(html) = &mut builder.html {
                    html.push_str(&text);
                } else {
                    builder.push_text(&text, line);
                }
            }
            Event::Code(text) => builder.push_inline(Inline::Code(text.to_string()), line),
            Event::InlineMath(text) => builder.push_inline(Inline::Math(text.to_string()), line),
            Event::DisplayMath(text) => {
                builder.flush();
                builder.current_blocks().push(Block::Math(text.to_string()));
            }
            Event::Html(text) => {
                if let Some(html) = &mut builder.html {
                    html.push_str(&text);
                } else {
                    builder.flush();
                    builder.current_blocks().push(Block::Html(text.to_string()));
                }
            }
            Event::InlineHtml(text) => {
                let lower = text.to_lowercase();
                if lower.starts_with("<br") {
                    builder.push_inline(Inline::Break, line);
                } else if !lower.starts_with("</") && !lower.starts_with('<') {
                    builder.push_text(&text, line);
                }
            }
            Event::FootnoteReference(label) => builder.push_inline(Inline::FootRef(label.to_string()), line),
            Event::SoftBreak | Event::HardBreak => {
                if builder.link.is_some() || builder.image.is_some() {
                    builder.push_inline(Inline::Text(" ".into(), builder.style), line);
                } else if builder.owner.is_some() {
                    builder.push_inline(Inline::Break, line);
                }
            }
            Event::Rule => {
                builder.flush();
                builder.current_blocks().push(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if let Some(Container::Item(item)) = builder.stack.last_mut() {
                    item.task = Some(done);
                } else {
                    builder.pending_task = Some(done);
                }
            }
        }
    }
    builder.flush();
    while builder.stack.len() > 1 {
        builder.close_container();
    }
    match builder.stack.pop() {
        Some(Container::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

#[derive(Clone)]
enum Interaction {
    Link(Target),
    Tag(String),
}

fn heading_size(level: usize, base: f32) -> f32 {
    match level {
        1 => base * 1.75,
        2 => base * 1.45,
        3 => base * 1.25,
        4 => base * 1.1,
        _ => base,
    }
}

fn format_for(style: Style, font: FontId, palette: &Palette, base_color: Color32) -> TextFormat {
    let mut format = TextFormat {
        font_id: if style.bold {
            FontId::new(font.size, egui::FontFamily::Name("semibold".into()))
        } else {
            font.clone()
        },
        color: base_color,
        italics: style.italic,
        line_height: Some(font.size * 1.55),
        ..Default::default()
    };
    if style.sup {
        format.font_id.size *= 0.75;
        format.valign = Align::TOP;
    }
    if style.strike {
        format.strikethrough = Stroke::new(1.0, base_color);
        format.color = palette.text_secondary;
    }
    if style.highlight {
        format.background = if palette.dark {
            Color32::from_rgba_unmultiplied(249, 174, 28, 70)
        } else {
            Color32::from_rgba_unmultiplied(255, 208, 0, 90)
        };
    }
    format
}

fn link_resolved(env: &Env<'_>, target: &Target) -> bool {
    match target {
        Target::External(_) => true,
        Target::Internal { target, .. } => target.is_empty() || env.vault.resolve(target, env.source).is_some(),
    }
}

fn inline_job(
    inlines: &[Inline],
    font: FontId,
    color: Color32,
    env: &Env<'_>,
    palette: &Palette,
    wrap: f32,
) -> (LayoutJob, Vec<(usize, usize, Interaction)>) {
    let mut job = LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: wrap,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut interactions = Vec::new();
    let mut chars = 0usize;
    let append = |job: &mut LayoutJob, text: &str, format: TextFormat, chars: &mut usize| {
        if text.is_empty() {
            return;
        }
        job.append(text, 0.0, format);
        *chars += text.chars().count();
    };
    for inline in inlines {
        match inline {
            Inline::Text(text, style) => {
                append(
                    &mut job,
                    text,
                    format_for(*style, font.clone(), palette, color),
                    &mut chars,
                );
            }
            Inline::Code(text) => {
                let format = TextFormat {
                    font_id: FontId::monospace(font.size * 0.9),
                    color: if palette.dark {
                        theme::rgb(0xF5A97F)
                    } else {
                        theme::rgb(0xB5442B)
                    },
                    background: palette.code_bg,
                    line_height: Some(font.size * 1.55),
                    ..Default::default()
                };
                append(&mut job, &format!("\u{2009}{text}\u{2009}"), format, &mut chars);
            }
            Inline::Math(text) => {
                let format = TextFormat {
                    font_id: FontId::monospace(font.size * 0.9),
                    color: palette.purple,
                    italics: true,
                    line_height: Some(font.size * 1.55),
                    ..Default::default()
                };
                append(&mut job, text, format, &mut chars);
            }
            Inline::Link { label, target } => {
                let resolved = link_resolved(env, target);
                let link_color = if resolved {
                    palette.accent
                } else {
                    palette.accent.gamma_multiply(0.6)
                };
                let start = chars;
                let label: Vec<(String, Style)> = if label.iter().all(|(t, _)| t.trim().is_empty()) {
                    let text = match target {
                        Target::External(url) => url.clone(),
                        Target::Internal { target, subpath } => {
                            let base = sooth_vault::stem_of(target).to_string();
                            if subpath.is_empty() {
                                base
                            } else {
                                format!("{base} > {}", subpath.trim_start_matches('#'))
                            }
                        }
                    };
                    vec![(text, Style::default())]
                } else {
                    label.clone()
                };
                for (text, style) in &label {
                    let mut format = format_for(*style, font.clone(), palette, link_color);
                    if matches!(target, Target::External(_)) {
                        format.underline = Stroke::new(1.0, link_color.gamma_multiply(0.5));
                    }
                    append(&mut job, text, format, &mut chars);
                }
                if matches!(target, Target::External(_)) {
                    let format = TextFormat {
                        font_id: FontId::proportional(font.size * 0.8),
                        color: link_color,
                        ..Default::default()
                    };
                    append(&mut job, "\u{2197}", format, &mut chars);
                }
                interactions.push((start, chars, Interaction::Link(target.clone())));
            }
            Inline::Tag(name) => {
                let start = chars;
                let format = TextFormat {
                    font_id: FontId::new(font.size * 0.92, egui::FontFamily::Name("medium".into())),
                    color: palette.accent,
                    background: palette.accent_soft,
                    line_height: Some(font.size * 1.55),
                    ..Default::default()
                };
                append(&mut job, &format!("#{name}"), format, &mut chars);
                interactions.push((start, chars, Interaction::Tag(name.clone())));
            }
            Inline::Break => append(
                &mut job,
                "\n",
                format_for(Style::default(), font.clone(), palette, color),
                &mut chars,
            ),
            Inline::FootRef(label) => {
                let format = TextFormat {
                    font_id: FontId::proportional(font.size * 0.7),
                    color: palette.accent,
                    valign: Align::TOP,
                    ..Default::default()
                };
                append(&mut job, &format!("[{label}]"), format, &mut chars);
            }
            Inline::Embed(embed) => {
                let format = format_for(Style::default(), font.clone(), palette, palette.accent);
                let start = chars;
                append(
                    &mut job,
                    &format!("{} {}", icons::LINK_SIMPLE, embed.target),
                    format,
                    &mut chars,
                );
                interactions.push((
                    start,
                    chars,
                    Interaction::Link(Target::Internal {
                        target: embed.target.clone(),
                        subpath: embed.subpath.clone(),
                    }),
                ));
            }
        }
    }
    if !env.find.is_empty() {
        let found = super::highlight::match_positions(&job.text, env.find);
        super::highlight::mark_matches(&mut job, &found, env.find.len(), None, palette);
    }
    (job, interactions)
}

fn hover_preview(response: &egui::Response, target: &str, subpath: &str, env: &mut Env<'_>) {
    let resolved = if target.is_empty() {
        Some(env.source.to_string())
    } else {
        env.vault.resolve(target, env.source)
    };
    let Some(rel) = resolved.filter(|r| r.ends_with(".md")) else {
        let tip = if target.is_empty() {
            subpath.to_string()
        } else {
            format!("{target}{subpath}")
        };
        response
            .clone()
            .on_hover_text(tf("markdown.link_missing", &[("target", &tip)]));
        return;
    };
    if env.depth >= 2 {
        response.clone().on_hover_text(&rel);
        return;
    }
    let Some(note) = env.vault.notes.get(&rel) else {
        return;
    };
    let content = note.content.clone();
    let (text, offset) = match (!subpath.is_empty())
        .then(|| parse::section_range(&content, &note.meta, subpath))
        .flatten()
    {
        Some((start, end)) => (
            content
                .lines()
                .skip(start)
                .take(end - start)
                .collect::<Vec<_>>()
                .join("\n"),
            start,
        ),
        None => (content.lines().take(80).collect::<Vec<_>>().join("\n"), 0),
    };
    response.clone().on_hover_ui(|ui| {
        ui.set_max_width(440.0);
        let palette = Palette::of(ui.ctx());
        ui.label(
            RichText::new(sooth_vault::stem_of(&rel))
                .font(theme::semibold(13.0))
                .color(palette.text_secondary),
        );
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            let mut nested = Env {
                vault: env.vault,
                media: env.media,
                actions: env.actions,
                plugins: None,
                source: &rel,
                depth: env.depth + 2,
                font_size: env.font_size * 0.88,
                dark: env.dark,
                line_marks: None,
                find: "",
            };
            render(ui, &text, &mut nested, offset);
        });
    });
}

fn query_block(ui: &mut Ui, query: &str, env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let hits = cached(
        &QUERIES,
        key_of((query.trim(), env.vault.generation, &env.vault.root)),
        || env.vault.search(query.trim(), 50),
    );
    Frame::new()
        .fill(palette.well)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!(
                    "{}  {}",
                    icons::MAGNIFYING_GLASS,
                    tn("markdown.query_results", hits.len() as u64, &[("query", &query.trim())])
                ))
                .font(theme::mono(11.5))
                .color(palette.text_tertiary),
            );
            ui.add_space(4.0);
            for hit in hits.iter() {
                let response = ui
                    .add(
                        egui::Label::new(
                            RichText::new(sooth_vault::stem_of(&hit.path))
                                .font(theme::medium(13.0))
                                .color(palette.accent),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked() {
                    env.actions.push(HostAction::Open {
                        path: hit.path.clone(),
                        new_tab: ui.input(|i| i.modifiers.command),
                    });
                }
                for line in hit.lines.iter().take(2) {
                    let text: String = line.text.trim().chars().take(160).collect();
                    let response = ui
                        .add(
                            egui::Label::new(
                                RichText::new(text)
                                    .font(theme::regular(12.0))
                                    .color(palette.text_secondary),
                            )
                            .wrap()
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if response.clicked() {
                        env.actions.push(HostAction::ScrollTo {
                            path: hit.path.clone(),
                            line: line.line,
                        });
                    }
                }
                ui.add_space(4.0);
            }
        });
}

fn show_inlines(ui: &mut Ui, inlines: &[Inline], font: FontId, color: Color32, env: &mut Env<'_>) -> egui::Response {
    let palette = Palette::of(ui.ctx());
    let wrap = ui.available_width().max(40.0);
    let (job, interactions) = inline_job(inlines, font, color, env, &palette, wrap);
    let galley = ui.painter().layout_job(job);
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::click());
    let mut hovered_interaction = None;
    if let Some(pointer) = response.hover_pos() {
        let cursor = galley.cursor_from_pos(pointer - rect.min);
        let index = cursor.index.0;
        let row_hit = galley.rows.iter().any(|row| {
            row.rect().translate(rect.min.to_vec2()).expand(1.0).contains(pointer)
                && pointer.x <= rect.min.x + row.rect().max.x
        });
        if row_hit {
            hovered_interaction = interactions
                .iter()
                .find(|(start, end, _)| index >= *start && index < *end)
                .cloned();
        }
    }
    ui.painter().galley(rect.min, galley.clone(), color);
    if let Some((start, end, interaction)) = &hovered_interaction {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let mut row_start = 0usize;
        for row in &galley.rows {
            let count = row.char_count_including_newline().0;
            let row_end = row_start + row.char_count_excluding_newline().0;
            let current_start = row_start;
            row_start += count;
            if *end <= current_start || *start >= row_end {
                continue;
            }
            let from = (*start).max(current_start) - current_start;
            let to = (*end).min(row_end) - current_start;
            let x0 = row.x_offset(egui::text::CharIndex(from));
            let x1 = row.x_offset(egui::text::CharIndex(to));
            let y = rect.min.y + row.rect().max.y - 2.0;
            ui.painter().hline(
                (rect.min.x + row.pos.x + x0)..=(rect.min.x + row.pos.x + x1),
                y,
                Stroke::new(1.0, palette.accent),
            );
        }
        if let Interaction::Link(Target::Internal { target, subpath }) = interaction {
            hover_preview(&response, target, subpath, env);
        }
        if response.clicked() || response.middle_clicked() {
            let new_tab = response.middle_clicked() || ui.input(|i| i.modifiers.command);
            match interaction {
                Interaction::Link(Target::Internal { target, subpath }) => env.actions.push(HostAction::OpenLink {
                    link: format!("{target}{subpath}"),
                    from: env.source.to_string(),
                    new_tab,
                }),
                Interaction::Link(Target::External(url)) => env.actions.push(HostAction::OpenUrl(url.clone())),
                Interaction::Tag(tag) => env.actions.push(HostAction::OpenTag(tag.clone())),
            }
        }
    }
    response
}

fn callout_style(kind: &str, palette: &Palette) -> (Color32, &'static str) {
    match kind {
        "note" | "info" | "todo" => (palette.blue, icons::INFO),
        "abstract" | "summary" | "tldr" => (theme::rgb(0x00BFBC), icons::LIST),
        "tip" | "hint" | "important" => (theme::rgb(0x00BFA5), icons::LIGHTNING),
        "success" | "check" | "done" => (palette.green, icons::CHECK_CIRCLE),
        "question" | "help" | "faq" => (palette.orange, icons::INFO),
        "warning" | "caution" | "attention" => (palette.orange, icons::WARNING),
        "failure" | "fail" | "missing" => (palette.red, icons::X_CIRCLE),
        "danger" | "error" | "bug" => (palette.red, icons::LIGHTNING),
        "example" => (palette.purple, icons::LIST_BULLETS),
        "quote" | "cite" => (palette.text_secondary, icons::QUOTES),
        "transcript" | "transcricao" | "transcrição" => (palette.purple, icons::WAVEFORM),
        _ => (palette.blue, icons::PENCIL_SIMPLE),
    }
}

fn block_line(block: &Block) -> Option<usize> {
    match block {
        Block::Heading { line, .. }
        | Block::Paragraph { line, .. }
        | Block::Code { line, .. }
        | Block::Callout { line, .. }
        | Block::Table { line, .. } => Some(*line),
        Block::List { items, .. } => items.first().map(|item| item.line),
        _ => None,
    }
}

pub fn render(ui: &mut Ui, text: &str, env: &mut Env<'_>, line_offset: usize) {
    let (body, offset) = match parse::split_frontmatter(text) {
        Some((yaml, body, lines)) => {
            if env.depth == 0 {
                properties(ui, yaml, env);
            }
            (body, lines)
        }
        None => (text, 0),
    };
    let blocks = build_cached(body, line_offset + offset);
    let mut footnotes = Vec::new();
    for block in blocks.iter() {
        if let Block::Footnote { .. } = block {
            footnotes.push(block.clone());
            continue;
        }
        if env.depth == 0
            && let Some(line) = block_line(block)
            && let Some(marks) = env.line_marks.as_deref_mut()
        {
            marks.push((line, ui.cursor().min.y));
        }
        render_block(ui, block, env);
    }
    if !footnotes.is_empty() {
        ui.add_space(10.0);
        widgets::separator(ui);
        ui.add_space(6.0);
        let palette = Palette::of(ui.ctx());
        for block in &footnotes {
            if let Block::Footnote { label, blocks } = block {
                ui.horizontal_top(|ui| {
                    ui.label(
                        RichText::new(format!("{label}."))
                            .font(theme::mono(env.font_size * 0.8))
                            .color(palette.text_secondary),
                    );
                    ui.vertical(|ui| {
                        let saved = env.font_size;
                        env.font_size = saved * 0.88;
                        for inner in blocks {
                            render_block(ui, inner, env);
                        }
                        env.font_size = saved;
                    });
                });
            }
        }
    }
}

fn properties(ui: &mut Ui, yaml: &str, env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let parsed = cached(&FRONTMATTER, key_of(yaml), || parse::parse_frontmatter(yaml));
    let Some(serde_json::Value::Object(map)) = parsed.as_ref() else {
        return;
    };
    if map.is_empty() {
        return;
    }
    let id = ui.scope_id().with(("properties", env.source));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
    Frame::new()
        .fill(palette.well)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let header = ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if open { icons::CARET_DOWN } else { icons::CARET_RIGHT })
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
                ui.label(
                    RichText::new(t("markdown.properties"))
                        .font(theme::medium(13.0))
                        .color(palette.text_secondary),
                );
            });
            if ui
                .interact(header.response.rect, id.with("toggle"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                open = !open;
            }
            if !open {
                return;
            }
            ui.add_space(4.0);
            for (key, value) in map {
                ui.horizontal_wrapped(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(130.0, 20.0), Sense::hover());
                    ui.painter().text(
                        pos2(rect.min.x, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        key,
                        theme::regular(12.5),
                        palette.text_secondary,
                    );
                    let values: Vec<String> = match value {
                        serde_json::Value::Array(items) => items.iter().map(value_text).collect(),
                        other => vec![value_text(other)],
                    };
                    for value in values {
                        if key == "tags" || key == "tag" {
                            let name = value.trim_start_matches('#').to_string();
                            if widgets::chip(ui, &format!("#{name}"), palette.accent, palette.accent_soft)
                                .interact(Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                env.actions.push(HostAction::OpenTag(name));
                            }
                        } else if value.starts_with("[[") && value.ends_with("]]") {
                            let inner = &value[2..value.len() - 2];
                            let response = ui.add(
                                egui::Label::new(
                                    RichText::new(inner.split('|').next_back().unwrap_or(inner))
                                        .font(theme::regular(12.5))
                                        .color(palette.accent),
                                )
                                .sense(Sense::click()),
                            );
                            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                env.actions.push(HostAction::OpenLink {
                                    link: inner.split('|').next().unwrap_or(inner).to_string(),
                                    from: env.source.to_string(),
                                    new_tab: false,
                                });
                            }
                        } else {
                            ui.label(RichText::new(value).font(theme::regular(12.5)).color(palette.text));
                        }
                    }
                });
            }
        });
    ui.data_mut(|d| d.insert_temp(id, open));
    ui.add_space(8.0);
}

fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn render_block(ui: &mut Ui, block: &Block, env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let base = env.font_size;
    match block {
        Block::Heading { level, inlines, .. } => {
            ui.add_space(if *level <= 2 { base * 0.6 } else { base * 0.4 });
            let font = if *level <= 2 {
                theme::bold(heading_size(*level, base))
            } else {
                theme::display(heading_size(*level, base))
            };
            show_inlines(ui, inlines, font, palette.text, env);
            if *level <= 2 {
                ui.add_space(2.0);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter()
                    .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, palette.separator));
            }
            ui.add_space(base * 0.3);
        }
        Block::Paragraph { inlines, .. } => {
            render_paragraph(ui, inlines, env);
            ui.add_space(base * 0.4);
        }
        Block::Code { lang, text, .. } if lang == "query" => {
            query_block(ui, text, env);
            ui.add_space(base * 0.55);
        }
        Block::Code { lang, text, .. } => {
            let note = env.source.to_string();
            if !lang.is_empty()
                && let Some(plugins) = env.plugins.as_deref_mut()
            {
                let mut cx = plugins::Context {
                    vault: env.vault,
                    media: env.media,
                    actions: env.actions,
                    active_file: Some(note.clone()),
                    has_editor: false,
                    dark: env.dark,
                };
                if plugins.code_block(ui, lang, text, &note, &mut cx) {
                    ui.add_space(base * 0.5);
                    return;
                }
            }
            if lang == "mermaid" {
                mermaid_block(ui, text, base, env.dark);
            } else {
                code_block(ui, lang, text, base);
            }
            ui.add_space(base * 0.55);
        }
        Block::Quote(blocks) => {
            quote_frame(ui, palette.separator, |ui| {
                for inner in blocks {
                    render_block(ui, inner, env);
                }
            });
            ui.add_space(base * 0.4);
        }
        Block::Callout {
            kind,
            title,
            fold,
            blocks,
            line,
        } => {
            let (color, icon) = callout_style(kind, &palette);
            let id = ui.scope_id().with(("callout", env.source, *line, env.depth));
            let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(fold.is_none_or(|f| f));
            Frame::new()
                .fill(theme::tint(color, if palette.dark { 26 } else { 20 }))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let header = ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).font(theme::icon_fill(base)).color(color));
                        let mut styled = title.clone();
                        for inline in &mut styled {
                            if let Inline::Text(_, style) = inline {
                                style.bold = true;
                            }
                        }
                        show_inlines(ui, &styled, theme::semibold(base), color, env);
                        if fold.is_some() {
                            ui.label(
                                RichText::new(if open { icons::CARET_DOWN } else { icons::CARET_RIGHT })
                                    .font(theme::regular(base * 0.85))
                                    .color(color),
                            );
                        }
                    });
                    if fold.is_some()
                        && ui
                            .interact(header.response.rect, id.with("fold"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        open = !open;
                    }
                    if open && !blocks.is_empty() {
                        ui.add_space(4.0);
                        for inner in blocks {
                            render_block(ui, inner, env);
                        }
                    }
                });
            ui.data_mut(|d| d.insert_temp(id, open));
            ui.add_space(base * 0.6);
        }
        Block::List { start, items } => {
            for (index, item) in items.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    let marker_width = if start.is_some() { base * 1.8 } else { base * 1.3 };
                    let (rect, response) = ui.allocate_exact_size(vec2(marker_width, base * 1.45), Sense::click());
                    match item.task {
                        Some(done) => {
                            let size = base * 0.95;
                            let boxed = egui::Rect::from_center_size(rect.center() + vec2(2.0, 0.0), vec2(size, size));
                            if done {
                                ui.painter().rect_filled(boxed, 4, palette.accent);
                                ui.painter().text(
                                    boxed.center(),
                                    egui::Align2::CENTER_CENTER,
                                    icons::CHECK,
                                    theme::icon_fill(size * 0.8),
                                    Color32::WHITE,
                                );
                            } else {
                                ui.painter().rect_stroke(
                                    boxed,
                                    4,
                                    Stroke::new(
                                        1.5,
                                        if response.hovered() {
                                            palette.accent
                                        } else {
                                            palette.text_tertiary
                                        },
                                    ),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                env.actions.push(HostAction::ToggleTask {
                                    path: env.source.to_string(),
                                    line: item.line,
                                });
                            }
                        }
                        None => match start {
                            Some(first) => {
                                ui.painter().text(
                                    pos2(rect.max.x - 4.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    format!("{}.", first + index as u64),
                                    theme::regular(base * 0.95),
                                    palette.text_secondary,
                                );
                            }
                            None => {
                                ui.painter().circle_filled(
                                    rect.center() + vec2(1.0, 0.0),
                                    base * 0.16,
                                    palette.text_secondary,
                                );
                            }
                        },
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let done = item.task == Some(true);
                        for (block_index, inner) in item.blocks.iter().enumerate() {
                            if done
                                && block_index == 0
                                && let Block::Paragraph { inlines, line } = inner
                            {
                                let struck: Vec<Inline> = inlines
                                    .iter()
                                    .cloned()
                                    .map(|i| match i {
                                        Inline::Text(t, mut s) => {
                                            s.strike = true;
                                            Inline::Text(t, s)
                                        }
                                        other => other,
                                    })
                                    .collect();
                                let _ = line;
                                render_paragraph(ui, &struck, env);
                                continue;
                            }
                            if let Block::Paragraph { inlines, .. } = inner {
                                render_paragraph(ui, inlines, env);
                                continue;
                            }
                            render_block(ui, inner, env);
                        }
                    });
                });
            }
            ui.add_space(base * 0.3);
        }
        Block::Table { aligns, rows, .. } => {
            table(ui, aligns, rows, env);
            ui.add_space(base * 0.6);
        }
        Block::Rule => {
            ui.add_space(base * 0.5);
            widgets::separator(ui);
            ui.add_space(base * 0.5);
        }
        Block::Math(text) => {
            Frame::new()
                .fill(palette.well)
                .corner_radius(8)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(text.trim())
                                .font(theme::mono(base * 0.95))
                                .italics()
                                .color(palette.purple),
                        );
                    });
                });
            ui.add_space(base * 0.5);
        }
        Block::Html(html) => {
            let cleaned = strip_html(html);
            if !cleaned.trim().is_empty() {
                ui.label(
                    RichText::new(cleaned.trim())
                        .font(theme::regular(base))
                        .color(palette.text_secondary),
                );
                ui.add_space(base * 0.4);
            }
        }
        Block::Footnote { blocks, .. } => {
            for inner in blocks {
                render_block(ui, inner, env);
            }
        }
    }
}

const TABLE_GAP: f32 = 16.0;
const TABLE_MAX_WORD: f32 = 220.0;

fn column_widths(natural: &[f32], minimum: &[f32], available: f32) -> Vec<f32> {
    if natural.iter().sum::<f32>() <= available {
        return natural.to_vec();
    }
    let floor: Vec<f32> = natural
        .iter()
        .zip(minimum)
        .map(|(&natural, &minimum)| minimum.min(natural).min(TABLE_MAX_WORD))
        .collect();
    if floor.iter().sum::<f32>() >= available {
        return floor;
    }
    let mut widths: Vec<Option<f32>> = vec![None; natural.len()];
    loop {
        let fixed: f32 = widths.iter().flatten().sum();
        let open: Vec<usize> = (0..natural.len()).filter(|&col| widths[col].is_none()).collect();
        if open.is_empty() {
            break;
        }
        let remaining = (available - fixed).max(0.0);
        let wanted: f32 = open.iter().map(|&col| natural[col]).sum();
        let share = |col: usize| remaining * natural[col] / wanted.max(1.0);
        let mut changed = false;
        for &col in &open {
            if share(col) < floor[col] {
                widths[col] = Some(floor[col]);
                changed = true;
            } else if share(col) >= natural[col] {
                widths[col] = Some(natural[col]);
                changed = true;
            }
        }
        if !changed {
            for &col in &open {
                widths[col] = Some(share(col));
            }
            break;
        }
    }
    widths.into_iter().map(|width| width.unwrap_or(0.0)).collect()
}

fn table(ui: &mut Ui, aligns: &[Alignment], rows: &[Row], env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let base = env.font_size;
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let font_of = |row_index: usize| {
        if row_index == 0 {
            theme::semibold(base * 0.95)
        } else {
            theme::regular(base * 0.95)
        }
    };
    let mut natural = vec![0.0f32; columns];
    let mut minimum = vec![0.0f32; columns];
    for (row_index, row) in rows.iter().enumerate() {
        for (col, cell) in row.iter().enumerate() {
            let (job, _) = inline_job(cell, font_of(row_index), palette.text, env, &palette, f32::INFINITY);
            let longest_word = job
                .text
                .split_whitespace()
                .max_by_key(|word| word.chars().count())
                .unwrap_or("")
                .to_string();
            let width = ui.painter().layout_job(job).size().x.ceil() + 1.0;
            natural[col] = natural[col].max(width);
            let word = ui
                .painter()
                .layout_no_wrap(longest_word, font_of(row_index), palette.text)
                .size()
                .x
                .ceil()
                + 1.0;
            minimum[col] = minimum[col].max(word);
        }
    }
    let margin = Margin::symmetric(10, 6);
    let chrome = margin.sum().x + 2.0 + TABLE_GAP * (columns - 1) as f32;
    let widths = column_widths(&natural, &minimum, (ui.available_width() - chrome).max(60.0));
    egui::ScrollArea::horizontal()
        .id_salt(ui.scope_id().with(("table", rows.len(), env.depth)))
        .show(ui, |ui| {
            Frame::new()
                .stroke(Stroke::new(1.0, palette.separator))
                .corner_radius(8)
                .inner_margin(margin)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(TABLE_GAP, 6.0);
                    for (row_index, row) in rows.iter().enumerate() {
                        let stripe = ui.painter().add(egui::Shape::Noop);
                        let line = ui
                            .horizontal_top(|ui| {
                                for (col, width) in widths.iter().copied().enumerate() {
                                    let layout = match aligns.get(col).copied().unwrap_or(Alignment::None) {
                                        Alignment::Center => Layout::top_down(Align::Center),
                                        Alignment::Right => Layout::top_down(Align::Max),
                                        _ => Layout::top_down(Align::Min),
                                    };
                                    ui.allocate_ui_with_layout(vec2(width, 0.0), layout, |ui| {
                                        ui.set_width(width);
                                        ui.add_space(2.0);
                                        if let Some(cell) = row.get(col) {
                                            show_inlines(ui, cell, font_of(row_index), palette.text, env);
                                        }
                                    });
                                }
                            })
                            .response
                            .rect;
                        if row_index % 2 == 1 {
                            ui.painter().set(
                                stripe,
                                egui::Shape::rect_filled(line.expand2(vec2(6.0, 2.0)), 4, ui.visuals().faint_bg_color),
                            );
                        }
                    }
                });
        });
}

fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn quote_frame(ui: &mut Ui, bar: Color32, add: impl FnOnce(&mut Ui)) {
    let response = Frame::new()
        .inner_margin(Margin {
            left: 16,
            right: 4,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    let rect = response.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(rect.min, pos2(rect.min.x + 3.0, rect.max.y)),
        2,
        bar,
    );
}

pub fn code_block(ui: &mut Ui, lang: &str, text: &str, base: f32) {
    let palette = Palette::of(ui.ctx());
    Frame::new()
        .fill(palette.code_bg)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if !lang.is_empty() {
                    ui.label(
                        RichText::new(lang.to_uppercase())
                            .font(theme::mono_medium(10.5))
                            .color(palette.text_tertiary),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button_ex(ui, icons::COPY, t("markdown.copy"), 20.0, None).clicked() {
                        ui.ctx().copy_text(text.trim_end_matches('\n').to_string());
                    }
                });
            });
            let source = text.trim_end_matches('\n');
            let size = base * 0.86;
            match code::highlight(source, lang, &palette, size) {
                Some(job) => {
                    let mut job = (*job).clone();
                    job.wrap.max_width = ui.available_width();
                    ui.add(egui::Label::new(job));
                }
                None => {
                    ui.add(egui::Label::new(RichText::new(source).font(theme::mono(size)).color(palette.text)).wrap());
                }
            }
        });
}

fn mermaid_block(ui: &mut Ui, text: &str, base: f32, dark: bool) {
    let palette = Palette::of(ui.ctx());
    let source = text.trim_end_matches('\n');
    let key = key_of((source, dark));
    let code_id = egui::Id::unique(("mermaid-code", key));
    let zoom_id = egui::Id::unique(("mermaid-zoom", key));
    let mut show_code = ui.data(|d| d.get_temp::<bool>(code_id)).unwrap_or(false);
    Frame::new()
        .fill(palette.code_bg)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("MERMAID")
                        .font(theme::mono_medium(10.5))
                        .color(palette.text_tertiary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button_ex(ui, icons::COPY, t("markdown.copy"), 20.0, None).clicked() {
                        ui.ctx().copy_text(source.to_string());
                    }
                    let (icon, tip) = if show_code {
                        (icons::TREE_STRUCTURE, t("markdown.show_diagram"))
                    } else {
                        (icons::CODE, t("markdown.show_code"))
                    };
                    if widgets::icon_button_ex(ui, icon, tip, 20.0, None).clicked() {
                        show_code = !show_code;
                        ui.data_mut(|d| d.insert_temp(code_id, show_code));
                    }
                });
            });
            let code = |ui: &mut Ui| {
                ui.add(
                    egui::Label::new(RichText::new(source).font(theme::mono(base * 0.86)).color(palette.text)).wrap(),
                );
            };
            if show_code {
                code(ui);
                return;
            }
            let slot = mermaid::diagram(ui, source, dark, palette.code_bg);
            match mermaid::texture(ui, &slot, key) {
                Ok(Some((texture, size))) => {
                    let shown = size * (ui.available_width() / size.x).min(1.0);
                    let response = ui
                        .vertical_centered(|ui| ui.add(egui::Image::new((texture.id(), shown)).sense(Sense::click())))
                        .inner
                        .on_hover_cursor(CursorIcon::ZoomIn)
                        .on_hover_text(t("markdown.click_to_zoom"));
                    if response.clicked() {
                        ui.data_mut(|d| d.insert_temp(zoom_id, true));
                    }
                    if ui.data(|d| d.get_temp::<bool>(zoom_id)).unwrap_or(false) {
                        mermaid_zoom(ui.ctx(), zoom_id, &texture, size);
                    }
                }
                Ok(None) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(
                            RichText::new(t("markdown.drawing_diagram"))
                                .font(theme::regular(base * 0.9))
                                .color(palette.text_secondary),
                        );
                    });
                }
                Err(error) => {
                    ui.label(
                        RichText::new(tf("markdown.diagram_error", &[("error", &error)]))
                            .font(theme::regular(base * 0.85))
                            .color(palette.red),
                    );
                    ui.add_space(4.0);
                    code(ui);
                }
            }
        });
}

fn mermaid_zoom(ctx: &egui::Context, zoom_id: egui::Id, texture: &egui::TextureHandle, size: egui::Vec2) {
    let screen = ctx.content_rect().size() * 0.9;
    let fit = (screen.x / size.x).min(screen.y / size.y);
    let scale = fit.clamp(0.8, 1.5);
    let viewport = (size * scale).min(screen);
    let mut close = false;
    let modal = egui::Modal::new(zoom_id.with("modal")).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = widgets::icon_button(ui, icons::X, t("markdown.close")).clicked();
            });
        });
        egui::ScrollArea::both()
            .max_width(viewport.x)
            .max_height(viewport.y)
            .min_scrolled_width(viewport.x)
            .min_scrolled_height(viewport.y)
            .show(ui, |ui| ui.add(egui::Image::new((texture.id(), size * scale))));
    });
    if close || modal.should_close() {
        ctx.data_mut(|d| d.remove::<bool>(zoom_id));
    }
}

fn render_paragraph(ui: &mut Ui, inlines: &[Inline], env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let font = theme::regular(env.font_size);
    let mut run: Vec<Inline> = Vec::new();
    let mut pending_break = false;
    for inline in inlines {
        match inline {
            Inline::Embed(embed) if !is_inline_embed(embed) => {
                if run
                    .iter()
                    .any(|i| !matches!(i, Inline::Break) && !matches!(i, Inline::Text(t, _) if t.trim().is_empty()))
                {
                    show_inlines(ui, &run, font.clone(), palette.text, env);
                }
                run.clear();
                render_embed(ui, embed, env);
                pending_break = true;
            }
            Inline::Link {
                target: Target::External(url),
                ..
            } if sooth_recordings::id_from_url(url).is_some() => {
                if run
                    .iter()
                    .any(|i| !matches!(i, Inline::Break) && !matches!(i, Inline::Text(t, _) if t.trim().is_empty()))
                {
                    show_inlines(ui, &run, font.clone(), palette.text, env);
                }
                run.clear();
                if let Some(id) = sooth_recordings::id_from_url(url) {
                    recording_card(ui, &id, env);
                }
                pending_break = true;
            }
            Inline::Break if pending_break => {
                pending_break = false;
            }
            other => {
                pending_break = false;
                run.push(other.clone());
            }
        }
    }
    if run.iter().any(|i| !matches!(i, Inline::Break)) {
        show_inlines(ui, &run, font, palette.text, env);
    }
}

fn is_inline_embed(embed: &Embed) -> bool {
    embed.url && !looks_like_image(&embed.target)
}

fn looks_like_image(target: &str) -> bool {
    FileKind::of(target.split('?').next().unwrap_or(target)) == FileKind::Image
}

fn parse_size(alias: &str) -> (Option<f32>, Option<f32>) {
    let spec = alias.rsplit('|').next().unwrap_or(alias).trim();
    if let Some((w, h)) = spec.split_once('x') {
        return (w.trim().parse().ok(), h.trim().parse().ok());
    }
    (spec.parse().ok(), None)
}

fn recording_card(ui: &mut Ui, id: &str, env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    let url = format!("{}{id}", sooth_recordings::LINK_PREFIX);
    let session = env.media.session(id);
    let width = ui.available_width().min(660.0);
    Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.separator))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            let Some(session) = session else {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        icons::MICROPHONE,
                        tf("markdown.recording_missing", &[("id", &id)])
                    ))
                    .color(palette.text_tertiary),
                );
                return;
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::MICROPHONE)
                        .font(theme::icon_fill(15.0))
                        .color(palette.red),
                );
                ui.label(
                    RichText::new(session.label())
                        .font(theme::bold(13.5))
                        .color(palette.text),
                );
                if !session.frames.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            icons::MONITOR,
                            tn("markdown.screens", session.frames.len() as u64, &[])
                        ))
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button_ex(ui, icons::ARROW_SQUARE_OUT, t("markdown.open_recording"), 26.0, None)
                        .clicked()
                    {
                        env.actions.push(HostAction::OpenUrl(url.clone()));
                    }
                    if session.has_media()
                        && widgets::icon_button_ex(
                            ui,
                            icons::TEXT_ALIGN_LEFT,
                            if session.transcript.is_some() {
                                t("markdown.transcribe_again")
                            } else {
                                t("markdown.transcribe")
                            },
                            26.0,
                            None,
                        )
                        .clicked()
                    {
                        env.actions.push(HostAction::Transcribe(url.clone()));
                    }
                });
            });
            match session.main_audio() {
                Some(audio) => {
                    ui.add_space(4.0);
                    let width = ui.available_width();
                    env.media
                        .audio_widget_labeled(ui, &url, &audio, width, &session.duration_text());
                }
                None => {
                    ui.label(
                        RichText::new(t("markdown.audio_elsewhere"))
                            .font(theme::regular(12.0))
                            .color(palette.text_tertiary),
                    );
                }
            }
        });
    ui.add_space(4.0);
}

fn render_embed(ui: &mut Ui, embed: &Embed, env: &mut Env<'_>) {
    let palette = Palette::of(ui.ctx());
    if embed.url {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::IMAGE).color(palette.text_secondary));
            if ui
                .add(egui::Label::new(RichText::new(&embed.target).color(palette.accent)).sense(Sense::click()))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                env.actions.push(HostAction::OpenUrl(embed.target.clone()));
            }
        });
        return;
    }
    let resolved = if embed.target.is_empty() {
        Some(env.source.to_string())
    } else {
        env.vault.resolve(&embed.target, env.source)
    };
    let Some(rel) = resolved else {
        let response = Frame::new()
            .fill(palette.fill)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}  {}",
                        icons::FILE_DASHED,
                        tf("markdown.embed_not_found", &[("target", &embed.target)])
                    ))
                    .font(theme::regular(13.0))
                    .color(palette.text_secondary),
                );
            })
            .response
            .interact(Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(t("markdown.click_to_create"));
        if response.clicked() {
            env.actions.push(HostAction::OpenLink {
                link: embed.target.clone(),
                from: env.source.to_string(),
                new_tab: false,
            });
        }
        return;
    };
    let (width, height) = parse_size(&embed.alias);
    if let Some(plugins) = env.plugins.as_deref_mut()
        && plugins.handler_for(env.vault, &rel).is_some()
    {
        let request = EmbedRequest {
            path: rel.clone().into(),
            subpath: embed.subpath.clone(),
            alias: embed.alias.clone(),
            width,
            height,
            source: env.source.into(),
        };
        let mut cx = plugins::Context {
            vault: env.vault,
            media: env.media,
            actions: env.actions,
            active_file: Some(env.source.to_string()),
            has_editor: false,
            dark: env.dark,
        };
        if plugins.embed(ui, &request, &mut cx) {
            ui.add_space(6.0);
            return;
        }
    }
    let abs = env.vault.abs(&rel);
    match FileKind::of(&rel) {
        FileKind::Image => {
            let response = env.media.image_widget(ui, &rel, &abs, width, height);
            if response.double_clicked() {
                env.actions.push(HostAction::Open {
                    path: rel,
                    new_tab: true,
                });
            }
        }
        FileKind::Audio => {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 40.0).min(620.0);
                env.media.audio_widget(ui, &rel, &abs, width);
                if crate::media::is_opus(&abs)
                    && widgets::icon_button_ex(ui, icons::TEXT_ALIGN_LEFT, t("markdown.transcribe"), 28.0, None)
                        .clicked()
                {
                    env.actions.push(HostAction::Transcribe(rel.clone()));
                }
            });
        }
        FileKind::Note => {
            if env.depth >= 3 || (rel == env.source && embed.subpath.is_empty()) {
                ui.label(RichText::new(format!("![[{}]]", embed.target)).color(palette.text_tertiary));
                return;
            }
            let Some(note) = env.vault.notes.get(&rel) else {
                return;
            };
            let content = note.content.clone();
            let section = if embed.subpath.is_empty() {
                None
            } else {
                parse::section_range(&content, &note.meta, &embed.subpath)
            };
            let (text, offset) = match section {
                Some((start, end)) => (
                    content
                        .lines()
                        .skip(start)
                        .take(end - start)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    start,
                ),
                None => (content.clone(), 0),
            };
            quote_frame(ui, palette.accent.gamma_multiply(0.7), |ui| {
                ui.horizontal(|ui| {
                    let title = if embed.subpath.is_empty() {
                        sooth_vault::stem_of(&rel).to_string()
                    } else {
                        format!("{} {}", sooth_vault::stem_of(&rel), embed.subpath)
                    };
                    ui.label(
                        RichText::new(title)
                            .font(theme::semibold(12.5))
                            .color(palette.text_secondary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button_ex(ui, icons::ARROW_UP_RIGHT, t("markdown.open_note"), 20.0, None)
                            .clicked()
                        {
                            env.actions.push(HostAction::OpenLink {
                                link: format!("{}{}", rel, embed.subpath),
                                from: env.source.to_string(),
                                new_tab: false,
                            });
                        }
                    });
                });
                let mut nested = Env {
                    vault: env.vault,
                    media: env.media,
                    actions: env.actions,
                    plugins: env.plugins.as_deref_mut(),
                    source: &rel,
                    depth: env.depth + 1,
                    font_size: env.font_size,
                    dark: env.dark,
                    line_marks: None,
                    find: "",
                };
                render(ui, &text, &mut nested, offset);
            });
            ui.add_space(6.0);
        }
        _ => {
            Frame::new()
                .fill(palette.fill)
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let icon = match FileKind::of(&rel) {
                            FileKind::Pdf => icons::FILE_PDF,
                            FileKind::Video => icons::MONITOR,
                            _ => icons::FILE,
                        };
                        ui.label(
                            RichText::new(icon)
                                .font(theme::regular(18.0))
                                .color(palette.text_secondary),
                        );
                        ui.label(
                            RichText::new(sooth_vault::name_of(&rel))
                                .font(theme::medium(13.0))
                                .color(palette.text),
                        );
                        if widgets::Button::new(t("markdown.open"))
                            .icon(icons::ARROW_SQUARE_OUT)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            crate::media::open_external(&abs);
                        }
                    });
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_columns_fit_the_available_width() {
        let roomy = column_widths(&[30.0, 120.0, 200.0], &[30.0, 60.0, 80.0], 1000.0);
        assert_eq!(roomy, vec![30.0, 120.0, 200.0]);
        let widths = column_widths(&[30.0, 170.0, 420.0, 430.0], &[30.0, 110.0, 90.0, 95.0], 500.0);
        assert_eq!(widths[0], 30.0);
        assert!(widths[1] >= 110.0);
        assert!((widths.iter().sum::<f32>() - 500.0).abs() < 0.5);
        let squeezed = column_widths(&[400.0, 400.0, 400.0], &[120.0, 120.0, 900.0], 150.0);
        assert_eq!(squeezed, vec![120.0, 120.0, TABLE_MAX_WORD]);
    }

    fn kinds(blocks: &[Block]) -> Vec<&'static str> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Heading { .. } => "h",
                Block::Paragraph { .. } => "p",
                Block::Code { .. } => "code",
                Block::Quote(_) => "quote",
                Block::Callout { .. } => "callout",
                Block::List { .. } => "list",
                Block::Table { .. } => "table",
                Block::Rule => "hr",
                Block::Math(_) => "math",
                Block::Html(_) => "html",
                Block::Footnote { .. } => "fn",
            })
            .collect()
    }

    #[test]
    fn builds_obsidian_blocks() {
        let text = "# Title\n\nSome ==marked== text #tag [[Link|alias]] ![[img.png|200]]\n\n> [!warning]- Careful\n> body\n\n- [ ] task\n- [x] done\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n%% hidden [[x]] %%\n\n```rust\nfn main() {}\n```\n";
        let blocks = build(text, 0);
        assert_eq!(kinds(&blocks), vec!["h", "p", "callout", "list", "table", "code"]);
        if let Block::Callout {
            kind,
            fold,
            blocks: inner,
            ..
        } = &blocks[2]
        {
            assert_eq!(kind, "warning");
            assert_eq!(*fold, Some(false));
            assert_eq!(inner.len(), 1);
        }
        if let Block::List { items, .. } = &blocks[3] {
            assert_eq!(items[0].task, Some(false));
            assert_eq!(items[1].task, Some(true));
            assert_eq!(items[0].line, 7);
        }
        if let Block::Paragraph { inlines, .. } = &blocks[1] {
            assert!(inlines.iter().any(|i| matches!(i, Inline::Tag(t) if t == "tag")));
            assert!(
                inlines
                    .iter()
                    .any(|i| matches!(i, Inline::Text(t, s) if t == "marked" && s.highlight))
            );
            assert!(
                inlines
                    .iter()
                    .any(|i| matches!(i, Inline::Embed(e) if e.target == "img.png" && e.alias == "200"))
            );
            assert!(inlines.iter().any(
                |i| matches!(i, Inline::Link { target: Target::Internal { target, .. }, .. } if target == "Link")
            ));
        }
    }

    #[test]
    fn masks_comments_but_keeps_lines() {
        let masked = mask_comments("a %%b%% c\n%%\nhidden\n%%\nd `%%x%%`");
        assert_eq!(masked.lines().count(), 5);
        assert!(!masked.contains("hidden"));
        assert!(masked.contains("`%%x%%`"));
    }
}
