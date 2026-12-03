use std::sync::LazyLock;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontFamily, FontId, Stroke};
use regex::Regex;
use sooth_api::theme::{self, Palette};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Text,
    Dim,
    Code,
    CodeBlock,
    Link,
    Url,
    Tag,
    Marker,
    Frontmatter,
    Comment,
    Math,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Span {
    kind: Kind,
    bold: bool,
    italic: bool,
    strike: bool,
    highlight: bool,
    heading: u8,
    quote: bool,
}

impl Span {
    fn base(kind: Kind) -> Self {
        Self {
            kind,
            bold: false,
            italic: false,
            strike: false,
            highlight: false,
            heading: 0,
            quote: false,
        }
    }
}

static WIKI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(!?\[\[)([^\[\]\n]+?)(\]\])").expect("regex"));
static MDLINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(!?\[)([^\[\]\n]*)(\]\()([^()\n]*)(\))").expect("regex"));
static BOLD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\*\*|__)([^\s*_](?:.*?[^\s])?)(\*\*|__)").expect("regex"));
static ITALIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|[^*\w])([*_])([^\s*_](?:[^*_]*?[^\s*_])?)([*_])").expect("regex"));
static STRIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(~~)([^~]+?)(~~)").expect("regex"));
static HIGHLIGHT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(==)([^=]+?)(==)").expect("regex"));
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|[\s(\[,;])(#[\p{L}\p{N}_/\-]*[\p{L}_/\-][\p{L}\p{N}_/\-]*)").expect("regex"));
static LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])(\s+)(\[.\]\s)?").expect("regex"));
static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*>\s?)+").expect("regex"));
static CALLOUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[![A-Za-z0-9_\-]+\][+-]?").expect("regex"));
static BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s(\^[A-Za-z0-9\-]+)\s*$").expect("regex"));
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s<>()\[\]]+").expect("regex"));
static INLINE_MATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$[^\s$][^$\n]*?\$").expect("regex"));

fn paint(spans: &mut [Span], range: std::ops::Range<usize>, apply: impl Fn(&mut Span)) {
    let end = range.end.min(spans.len());
    for span in &mut spans[range.start.min(end)..end] {
        apply(span);
    }
}

fn protected(spans: &[Span], range: &std::ops::Range<usize>) -> bool {
    spans[range.start.min(spans.len())..range.end.min(spans.len())]
        .iter()
        .any(|s| matches!(s.kind, Kind::Code | Kind::Link | Kind::Url | Kind::Comment | Kind::Math))
}

fn code_spans(line: &str, spans: &mut [Span]) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            let fence = &line[i..i + ticks];
            if let Some(close) = line[i + ticks..].find(fence) {
                let end = i + ticks + close + ticks;
                paint(spans, i..end, |s| s.kind = Kind::Code);
                paint(spans, i..i + ticks, |s| s.kind = Kind::Dim);
                paint(spans, end - ticks..end, |s| s.kind = Kind::Dim);
                i = end;
                continue;
            }
            i += ticks;
            continue;
        }
        i += 1;
    }
}

fn comments(line: &str, spans: &mut [Span], in_comment: &mut bool) {
    let mut start = if *in_comment { Some(0) } else { None };
    let mut search = 0;
    while let Some(pos) = line[search..].find("%%") {
        let at = search + pos;
        if spans.get(at).is_some_and(|s| s.kind == Kind::Code) {
            search = at + 2;
            continue;
        }
        match start {
            Some(begin) => {
                paint(spans, begin..at + 2, |s| s.kind = Kind::Comment);
                start = None;
            }
            None => start = Some(at),
        }
        search = at + 2;
    }
    if let Some(begin) = start {
        paint(spans, begin..line.len(), |s| s.kind = Kind::Comment);
        *in_comment = true;
    } else {
        *in_comment = false;
    }
}

fn inline(line: &str, spans: &mut [Span]) {
    code_spans(line, spans);
    for m in INLINE_MATH.find_iter(line) {
        if !protected(spans, &m.range()) {
            paint(spans, m.range(), |s| s.kind = Kind::Math);
        }
    }
    for captures in WIKI.captures_iter(line) {
        let whole = captures.get(0).expect("match");
        if protected(spans, &whole.range()) {
            continue;
        }
        let open = captures.get(1).expect("open");
        let inner = captures.get(2).expect("inner");
        let close = captures.get(3).expect("close");
        paint(spans, open.range(), |s| s.kind = Kind::Dim);
        paint(spans, inner.range(), |s| s.kind = Kind::Link);
        if let Some(pipe) = inner.as_str().find('|') {
            paint(spans, inner.start()..inner.start() + pipe + 1, |s| s.kind = Kind::Dim);
        }
        paint(spans, close.range(), |s| s.kind = Kind::Dim);
    }
    for captures in MDLINK.captures_iter(line) {
        let whole = captures.get(0).expect("match");
        if protected(spans, &whole.range()) {
            continue;
        }
        paint(spans, captures.get(1).expect("g").range(), |s| s.kind = Kind::Dim);
        paint(spans, captures.get(2).expect("g").range(), |s| s.kind = Kind::Link);
        paint(spans, captures.get(3).expect("g").range(), |s| s.kind = Kind::Dim);
        paint(spans, captures.get(4).expect("g").range(), |s| s.kind = Kind::Url);
        paint(spans, captures.get(5).expect("g").range(), |s| s.kind = Kind::Dim);
    }
    for m in URL.find_iter(line) {
        if !protected(spans, &m.range()) {
            paint(spans, m.range(), |s| s.kind = Kind::Url);
        }
    }
    for (regex, apply) in [
        (&*BOLD, (|s: &mut Span| s.bold = true) as fn(&mut Span)),
        (&*STRIKE, |s: &mut Span| s.strike = true),
        (&*HIGHLIGHT, |s: &mut Span| s.highlight = true),
    ] {
        for captures in regex.captures_iter(line) {
            let whole = captures.get(0).expect("match");
            let open = captures.get(1).expect("open");
            let close = captures.get(3).expect("close");
            if spans[open.start()].kind == Kind::Code || spans[close.start()].kind == Kind::Code {
                continue;
            }
            paint(spans, whole.range(), apply);
            paint(spans, open.range(), |s| s.kind = Kind::Dim);
            paint(spans, close.range(), |s| s.kind = Kind::Dim);
        }
    }
    for captures in ITALIC.captures_iter(line) {
        let open = captures.get(2).expect("open");
        let body = captures.get(3).expect("body");
        let close = captures.get(4).expect("close");
        if open.as_str() != close.as_str() || spans[open.start()].kind != Kind::Text {
            continue;
        }
        paint(spans, open.start()..close.end(), |s| s.italic = true);
        paint(spans, open.range(), |s| s.kind = Kind::Dim);
        paint(spans, close.range(), |s| s.kind = Kind::Dim);
        let _ = body;
    }
    for captures in TAG.captures_iter(line) {
        let tag = captures.get(2).expect("tag");
        if !protected(spans, &tag.range()) {
            paint(spans, tag.range(), |s| s.kind = Kind::Tag);
        }
    }
    if let Some(captures) = BLOCK_ID.captures(line) {
        let id = captures.get(1).expect("id");
        paint(spans, id.range(), |s| s.kind = Kind::Dim);
    }
}

fn fence_of(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    for marker in ["```", "~~~"] {
        if trimmed.starts_with(marker) {
            let count = trimmed
                .chars()
                .take_while(|c| *c == marker.chars().next().unwrap_or('`'))
                .count();
            return Some(marker[..1].repeat(count));
        }
    }
    None
}

pub fn highlight(text: &str, palette: &Palette, base: f32, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: wrap,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut in_frontmatter = text.starts_with("---\n") || text.starts_with("---\r\n");
    let mut first = true;
    let mut fence: Option<String> = None;
    let mut in_comment = false;
    let mut in_math = false;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let mut spans = vec![Span::base(Kind::Text); raw.len()];
        if in_frontmatter {
            paint(&mut spans, 0..raw.len(), |s| s.kind = Kind::Frontmatter);
            if !first && (line == "---" || line == "...") {
                in_frontmatter = false;
            }
            if let Some(colon) = line.find(':')
                && !first
                && in_frontmatter
                && !line.starts_with(' ')
                && !line.starts_with('-')
            {
                paint(&mut spans, 0..colon, |s| s.bold = true);
            }
            first = false;
            emit(&mut job, raw, &spans, palette, base);
            continue;
        }
        first = false;
        if let Some(open) = &fence {
            let close = fence_of(line)
                .is_some_and(|f| f.starts_with(open.as_str()) && line.trim().chars().all(|c| c == '`' || c == '~'));
            paint(&mut spans, 0..raw.len(), |s| {
                s.kind = if close { Kind::Dim } else { Kind::CodeBlock }
            });
            if close {
                paint(&mut spans, 0..raw.len(), |s| s.kind = Kind::CodeBlock);
                paint(&mut spans, 0..line.len(), |s| s.kind = Kind::Dim);
                fence = None;
            }
            emit(&mut job, raw, &spans, palette, base);
            continue;
        }
        if !in_comment && let Some(open) = fence_of(line) {
            paint(&mut spans, 0..raw.len(), |s| s.kind = Kind::CodeBlock);
            paint(&mut spans, 0..line.len(), |s| s.kind = Kind::Dim);
            fence = Some(open);
            emit(&mut job, raw, &spans, palette, base);
            continue;
        }
        if in_math || (!in_comment && line.trim() == "$$") {
            paint(&mut spans, 0..raw.len(), |s| s.kind = Kind::Math);
            if line.trim() == "$$" {
                in_math = !in_math;
            }
            emit(&mut job, raw, &spans, palette, base);
            continue;
        }
        if let Some((level, _)) = sooth_vault::parse::heading_of(line) {
            let hashes = line.find(' ').unwrap_or(line.len()).min(line.len());
            paint(&mut spans, 0..raw.len(), |s| s.heading = level as u8);
            paint(&mut spans, 0..(hashes + 1).min(line.len()), |s| s.kind = Kind::Dim);
        } else if line
            .trim_start()
            .chars()
            .all(|c| c == '-' || c == '*' || c == '_' || c == ' ')
            && line.trim().len() >= 3
            && line
                .trim()
                .chars()
                .filter(|c| *c != ' ')
                .collect::<std::collections::HashSet<_>>()
                .len()
                == 1
        {
            paint(&mut spans, 0..line.len(), |s| s.kind = Kind::Dim);
            emit(&mut job, raw, &spans, palette, base);
            continue;
        }
        let mut content_start = 0;
        if let Some(m) = QUOTE.find(line) {
            paint(&mut spans, 0..raw.len(), |s| s.quote = true);
            paint(&mut spans, m.range(), |s| s.kind = Kind::Dim);
            content_start = m.end();
            if let Some(callout) = CALLOUT.find(&line[content_start..]) {
                let range = content_start + callout.start()..content_start + callout.end();
                paint(&mut spans, range, |s| {
                    s.kind = Kind::Tag;
                    s.bold = true;
                });
            }
        }
        if let Some(captures) = LIST.captures(&line[content_start..]) {
            let marker = captures.get(2).expect("marker");
            paint(
                &mut spans,
                content_start + marker.start()..content_start + marker.end(),
                |s| s.kind = Kind::Marker,
            );
            if let Some(task) = captures.get(4) {
                let range = content_start + task.start()..content_start + task.end();
                paint(&mut spans, range, |s| s.kind = Kind::Marker);
                if !task.as_str().starts_with("[ ]") {
                    let rest = content_start + task.end()..line.len();
                    paint(&mut spans, rest, |s| s.strike = true);
                }
            }
        }
        comments(line, &mut spans, &mut in_comment);
        if !in_comment || line.contains("%%") {
            inline(line, &mut spans);
        }
        emit(&mut job, raw, &spans, palette, base);
    }
    if text.is_empty() {
        job.append("", 0.0, format(Span::base(Kind::Text), palette, base));
    }
    job
}

fn emit(job: &mut LayoutJob, raw: &str, spans: &[Span], palette: &Palette, base: f32) {
    let mut start = 0;
    while start < raw.len() {
        let current = spans[start];
        let mut end = start + 1;
        while end < raw.len() && (spans[end] == current || !raw.is_char_boundary(end)) {
            end += 1;
        }
        job.append(&raw[start..end], 0.0, format(current, palette, base));
        start = end;
    }
}

fn format(span: Span, palette: &Palette, base: f32) -> TextFormat {
    let size = match span.heading {
        1 => base * 1.7,
        2 => base * 1.42,
        3 => base * 1.22,
        4 => base * 1.08,
        _ => base,
    };
    let mono = matches!(span.kind, Kind::Code | Kind::CodeBlock | Kind::Frontmatter | Kind::Math);
    let family = if mono {
        FontFamily::Monospace
    } else if span.heading > 0 {
        FontFamily::Name("bold".into())
    } else if span.bold {
        FontFamily::Name("semibold".into())
    } else {
        FontFamily::Proportional
    };
    let size = if mono { size * 0.9 } else { size };
    let code_color = if palette.dark {
        theme::rgb(0xF5A97F)
    } else {
        theme::rgb(0xB5442B)
    };
    let mut color = match span.kind {
        Kind::Text => {
            if span.quote {
                palette.text_secondary
            } else {
                palette.text
            }
        }
        Kind::Dim => palette.text_tertiary,
        Kind::Code => code_color,
        Kind::CodeBlock => palette.text,
        Kind::Link => palette.accent,
        Kind::Url => palette.blue,
        Kind::Tag => palette.accent,
        Kind::Marker => palette.accent,
        Kind::Frontmatter => palette.text_secondary,
        Kind::Comment => palette.text_tertiary,
        Kind::Math => palette.purple,
    };
    if span.strike && span.kind == Kind::Text {
        color = palette.text_secondary;
    }
    let mut format = TextFormat {
        font_id: FontId::new(size, family),
        color,
        italics: span.italic || span.kind == Kind::Comment,
        line_height: Some(base * if span.heading > 0 { 1.9 } else { 1.6 }),
        ..Default::default()
    };
    if span.strike {
        format.strikethrough = Stroke::new(1.0, palette.text_secondary);
    }
    if span.highlight {
        format.background = if palette.dark {
            Color32::from_rgba_unmultiplied(249, 174, 28, 70)
        } else {
            Color32::from_rgba_unmultiplied(255, 208, 0, 90)
        };
    } else if matches!(span.kind, Kind::Code | Kind::CodeBlock) {
        format.background = palette.code_bg;
    } else if span.kind == Kind::Tag {
        format.background = palette.accent_soft;
    }
    if span.kind == Kind::Url {
        format.underline = Stroke::new(1.0, palette.blue.gamma_multiply(0.5));
    }
    format
}

pub fn match_positions(text: &str, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return Vec::new();
    }
    lower.match_indices(needle).map(|(p, _)| p).collect()
}

pub fn mark_matches(job: &mut LayoutJob, matches: &[usize], length: usize, current: Option<usize>, palette: &Palette) {
    if matches.is_empty() || length == 0 {
        return;
    }
    let ranges: Vec<(usize, usize)> = matches
        .iter()
        .map(|&a| (a, a + length))
        .filter(|(_, b)| *b <= job.text.len())
        .collect();
    let mut sections = Vec::with_capacity(job.sections.len() + ranges.len() * 2);
    for section in job.sections.drain(..) {
        let (section_start, section_end) = (section.byte_range.start.0, section.byte_range.end.0);
        let first = ranges.partition_point(|(_, b)| *b <= section_start);
        let inside = ranges[first..]
            .iter()
            .take_while(|(a, _)| *a < section_end)
            .copied()
            .collect::<Vec<_>>();
        if inside.is_empty() {
            sections.push(section);
            continue;
        }
        let mut cuts = vec![section_start, section_end];
        for (a, b) in &inside {
            for edge in [*a, *b] {
                if edge > section_start && edge < section_end {
                    cuts.push(edge);
                }
            }
        }
        cuts.sort();
        cuts.dedup();
        for window in cuts.windows(2) {
            let mut piece = section.clone();
            piece.byte_range = egui::text::ByteIndex(window[0])..egui::text::ByteIndex(window[1]);
            if let Some((a, _)) = inside.iter().find(|(a, b)| window[0] >= *a && window[1] <= *b) {
                if Some(*a) == current {
                    piece.format.background = palette.orange;
                    piece.format.color = Color32::BLACK;
                } else {
                    piece.format.background = theme::tint(palette.orange, 110);
                }
            }
            sections.push(piece);
        }
    }
    job.sections = sections;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_all_text() {
        let palette = Palette::light();
        let text = "---\ntags: [a]\n---\n# Título **bold**\n- [x] feito ==alto== #tag [[Link|x]] `code` [md](u.md) ção\n```\nlet x = 1;\n```\n%% c %%\n> [!note] t\n";
        let job = highlight(text, &palette, 15.0, 400.0);
        assert_eq!(job.text, text);
        let mut covered = 0;
        for section in &job.sections {
            assert_eq!(section.byte_range.start.0, covered);
            covered = section.byte_range.end.0;
        }
        assert_eq!(covered, text.len());
    }
}
