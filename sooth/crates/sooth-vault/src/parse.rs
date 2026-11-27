use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Wiki,
    Markdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    pub subpath: String,
    pub alias: String,
    pub embed: bool,
    pub kind: LinkKind,
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

impl Link {
    pub fn display(&self) -> String {
        if !self.alias.is_empty() {
            return self.alias.clone();
        }
        let base = self.target.rsplit('/').next().unwrap_or(&self.target);
        let base = base.strip_suffix(".md").unwrap_or(base);
        if self.subpath.is_empty() {
            base.to_string()
        } else if base.is_empty() {
            self.subpath.trim_start_matches('#').to_string()
        } else {
            format!(
                "{base} > {}",
                self.subpath.trim_start_matches('#').trim_start_matches('^')
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub text: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct NoteMeta {
    pub frontmatter: Option<serde_json::Value>,
    pub frontmatter_lines: usize,
    pub aliases: Vec<String>,
    pub tags: Vec<Tag>,
    pub links: Vec<Link>,
    pub headings: Vec<Heading>,
    pub block_ids: Vec<(String, usize)>,
    pub tasks_total: usize,
    pub tasks_done: usize,
    pub words: usize,
}

impl NoteMeta {
    pub fn tag_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tags.iter().map(|t| t.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn has_frontmatter_key(&self, key: &str) -> bool {
        self.frontmatter
            .as_ref()
            .and_then(|f| f.as_object())
            .is_some_and(|map| map.contains_key(key))
    }
}

static WIKILINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(!?)\[\[([^\[\]\n]+?)\]\]").expect("wikilink regex"));
static MDLINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(!?)\[([^\[\]\n]*)\]\((<[^>\n]+>|[^()\s]+)(?:\s+"[^"\n]*")?\)"#).expect("markdown link regex")
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[\s(\[,;])#([\p{L}\p{N}_/\-]+)").expect("tag regex"));
static BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s\^([A-Za-z0-9\-]+)\s*$").expect("block id regex"));
static TASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s+\[(.)\]").expect("task regex"));

pub fn split_frontmatter(text: &str) -> Option<(&str, &str, usize)> {
    let rest = text.strip_prefix("---")?;
    let rest = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix('\n'))?;
    let mut offset = text.len() - rest.len();
    let mut lines = 1;
    for line in rest.split_inclusive('\n') {
        lines += 1;
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed == "---" || trimmed == "..." {
            let yaml = &text[text.len() - rest.len()..offset];
            let body = &text[offset + line.len()..];
            return Some((yaml, body, lines));
        }
        offset += line.len();
    }
    None
}

pub fn parse_frontmatter(yaml: &str) -> Option<serde_json::Value> {
    if yaml.trim().is_empty() {
        return Some(serde_json::Value::Object(Default::default()));
    }
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).ok()?;
    serde_json::to_value(value).ok()
}

fn string_list(value: Option<&serde_json::Value>) -> Vec<String> {
    match value {
        Some(serde_json::Value::String(s)) => s
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                serde_json::Value::String(s) => Some(s.trim().to_string()),
                serde_json::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

pub fn mask_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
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
                out.extend(std::iter::repeat_n(' ', line[i..end].chars().count()));
                i = end;
                continue;
            }
            out.push_str(fence);
            i += ticks;
            continue;
        }
        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn parse_link_target(raw: &str) -> (String, String, String) {
    let (path_part, alias) = match raw.split_once('|') {
        Some((p, a)) => (p, a.trim().to_string()),
        None => (raw, String::new()),
    };
    let (target, subpath) = match path_part.find('#') {
        Some(pos) => (path_part[..pos].trim().to_string(), path_part[pos..].trim().to_string()),
        None => (path_part.trim().to_string(), String::new()),
    };
    (target, subpath, alias)
}

pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 3 <= bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
            && let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn percent_encode_path(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn is_external(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    [
        "http://",
        "https://",
        "mailto:",
        "obsidian://",
        "sooth://",
        "file://",
        "ftp://",
        "tel:",
        "data:",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub fn links_in_line(line: &str, line_no: usize, out: &mut Vec<Link>) {
    let masked = mask_inline_code(line);
    for captures in WIKILINK.captures_iter(&masked) {
        let whole = captures.get(0).expect("match");
        let inner = &line[captures.get(2).expect("group").range()];
        let (target, subpath, alias) = parse_link_target(inner);
        if target.is_empty() && subpath.is_empty() {
            continue;
        }
        out.push(Link {
            target,
            subpath,
            alias,
            embed: !captures[1].is_empty(),
            kind: LinkKind::Wiki,
            line: line_no,
            start: whole.start(),
            end: whole.end(),
        });
    }
    for captures in MDLINK.captures_iter(&masked) {
        let whole = captures.get(0).expect("match");
        let raw_target = &line[captures.get(3).expect("group").range()];
        let raw_target = raw_target.trim_start_matches('<').trim_end_matches('>');
        if is_external(raw_target) {
            continue;
        }
        let decoded = percent_decode(raw_target);
        let (target, subpath) = match decoded.find('#') {
            Some(pos) => (decoded[..pos].to_string(), decoded[pos..].to_string()),
            None => (decoded.clone(), String::new()),
        };
        if target.is_empty() && subpath.is_empty() {
            continue;
        }
        out.push(Link {
            target,
            subpath,
            alias: line[captures.get(2).expect("group").range()].to_string(),
            embed: !captures[1].is_empty(),
            kind: LinkKind::Markdown,
            line: line_no,
            start: whole.start(),
            end: whole.end(),
        });
    }
}

pub fn tags_in_line(line: &str) -> Vec<(String, usize, usize)> {
    let masked = mask_inline_code(line);
    let mut tags = Vec::new();
    let mut link_ranges = Vec::new();
    for m in WIKILINK.find_iter(&masked).chain(MDLINK.find_iter(&masked)) {
        link_ranges.push(m.range());
    }
    for captures in TAG.captures_iter(&masked) {
        let group = captures.get(1).expect("group");
        let name = group.as_str();
        if name
            .chars()
            .all(|c| c.is_ascii_digit() || c == '/' || c == '-' || c == '_')
        {
            continue;
        }
        if link_ranges.iter().any(|r| r.contains(&group.start())) {
            continue;
        }
        if group.start() >= 2 && masked.as_bytes()[group.start() - 2] == b'&' {
            continue;
        }
        tags.push((name.trim_end_matches('/').to_string(), group.start() - 1, group.end()));
    }
    tags
}

pub fn heading_of(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let level = trimmed.bytes().take_while(|b| *b == b'#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim().to_string();
    Some((level, text))
}

pub fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    (count >= 3).then_some((first, count))
}

pub struct LineScanner<'a> {
    lines: std::iter::Enumerate<std::str::Lines<'a>>,
    fence: Option<(char, usize)>,
    in_comment: bool,
    in_math: bool,
    skip_until: usize,
}

pub enum LineKind {
    Text,
    Code,
    Comment,
    Math,
}

impl<'a> LineScanner<'a> {
    pub fn new(text: &'a str, skip_until: usize) -> Self {
        Self {
            lines: text.lines().enumerate(),
            fence: None,
            in_comment: false,
            in_math: false,
            skip_until,
        }
    }
}

impl<'a> Iterator for LineScanner<'a> {
    type Item = (usize, &'a str, LineKind);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (index, line) = self.lines.next()?;
            if index < self.skip_until {
                continue;
            }
            if let Some((ch, count)) = self.fence {
                if let Some((close_ch, close_count)) = fence_marker(line)
                    && close_ch == ch
                    && close_count >= count
                    && line.trim().chars().all(|c| c == ch)
                {
                    self.fence = None;
                }
                return Some((index, line, LineKind::Code));
            }
            if self.in_comment {
                if line.contains("%%") {
                    self.in_comment = false;
                }
                return Some((index, line, LineKind::Comment));
            }
            if self.in_math {
                if line.trim() == "$$" || line.trim_end().ends_with("$$") {
                    self.in_math = false;
                }
                return Some((index, line, LineKind::Math));
            }
            if let Some(marker) = fence_marker(line) {
                self.fence = Some(marker);
                return Some((index, line, LineKind::Code));
            }
            let trimmed = line.trim();
            if trimmed.starts_with("%%") && trimmed.matches("%%").count() % 2 == 1 {
                self.in_comment = true;
                return Some((index, line, LineKind::Comment));
            }
            if trimmed == "$$" || (trimmed.starts_with("$$") && !trimmed[2..].contains("$$")) {
                self.in_math = true;
                return Some((index, line, LineKind::Math));
            }
            return Some((index, line, LineKind::Text));
        }
    }
}

fn strip_inline_comments(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find("%%") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("%%") {
            Some(end) => {
                out.extend(std::iter::repeat_n(
                    ' ',
                    rest[start..start + 2 + end + 2].chars().count(),
                ));
                rest = &rest[start + 2 + end + 2..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn parse_note(text: &str) -> NoteMeta {
    let mut meta = NoteMeta::default();
    let mut body_start_line = 0;
    if let Some((yaml, _, lines)) = split_frontmatter(text) {
        body_start_line = lines;
        meta.frontmatter_lines = lines;
        meta.frontmatter = parse_frontmatter(yaml);
        if let Some(map) = meta.frontmatter.as_ref().and_then(|f| f.as_object()) {
            meta.aliases = string_list(map.get("aliases").or_else(|| map.get("alias")));
            for tag in string_list(map.get("tags").or_else(|| map.get("tag"))) {
                let name = tag.trim_start_matches('#').to_string();
                if !name.is_empty() {
                    meta.tags.push(Tag { name, line: 0 });
                }
            }
            for (key, value) in map {
                collect_frontmatter_links(key, value, &mut meta.links);
            }
        }
    }
    for (index, line, kind) in LineScanner::new(text, body_start_line) {
        if !matches!(kind, LineKind::Text) {
            continue;
        }
        let cleaned = strip_inline_comments(line);
        if let Some((level, heading)) = heading_of(&cleaned) {
            meta.headings.push(Heading {
                level,
                text: heading,
                line: index,
            });
        }
        links_in_line(&cleaned, index, &mut meta.links);
        for (name, _, _) in tags_in_line(&cleaned) {
            meta.tags.push(Tag { name, line: index });
        }
        if let Some(captures) = BLOCK_ID.captures(&cleaned) {
            meta.block_ids.push((captures[1].to_string(), index));
        }
        if let Some(captures) = TASK.captures(&cleaned) {
            meta.tasks_total += 1;
            if &captures[1] != " " {
                meta.tasks_done += 1;
            }
        }
        meta.words += cleaned
            .split_whitespace()
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .count();
    }
    meta
}

fn collect_frontmatter_links(_key: &str, value: &serde_json::Value, out: &mut Vec<Link>) {
    match value {
        serde_json::Value::String(s) => {
            let mut found = Vec::new();
            links_in_line(s, 0, &mut found);
            for mut link in found {
                link.start = 0;
                link.end = 0;
                out.push(link);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_frontmatter_links(_key, item, out);
            }
        }
        _ => {}
    }
}

pub fn heading_slug(text: &str) -> String {
    text.trim().to_lowercase()
}

pub fn find_heading_line(meta: &NoteMeta, subpath: &str) -> Option<usize> {
    let subpath = subpath.trim_start_matches('#');
    if let Some(block) = subpath.strip_prefix('^') {
        return meta.block_ids.iter().find(|(id, _)| id == block).map(|(_, line)| *line);
    }
    let last = subpath.rsplit('#').next().unwrap_or(subpath);
    let wanted = heading_slug(last);
    meta.headings
        .iter()
        .find(|h| heading_slug(&h.text) == wanted)
        .map(|h| h.line)
}

pub fn section_range(text: &str, meta: &NoteMeta, subpath: &str) -> Option<(usize, usize)> {
    let subpath = subpath.trim_start_matches('#');
    let total = text.lines().count();
    if let Some(block) = subpath.strip_prefix('^') {
        let line = meta.block_ids.iter().find(|(id, _)| id == block)?.1;
        let lines: Vec<&str> = text.lines().collect();
        let mut start = line;
        while start > 0 && !lines[start - 1].trim().is_empty() {
            start -= 1;
        }
        return Some((start, line + 1));
    }
    let last = subpath.rsplit('#').next().unwrap_or(subpath);
    let wanted = heading_slug(last);
    let position = meta.headings.iter().position(|h| heading_slug(&h.text) == wanted)?;
    let heading = &meta.headings[position];
    let end = meta.headings[position + 1..]
        .iter()
        .find(|h| h.level <= heading.level)
        .map(|h| h.line)
        .unwrap_or(total);
    Some((heading.line, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links_tags_and_frontmatter() {
        let text = "---\naliases: [Foo, Bar]\ntags: [alpha, '#beta']\n---\n# Title\nSee [[Other Note#Sec|alias]] and ![[img.png|300]].\nA [md](Some%20Note.md#x) link and [web](https://x.y).\n#gamma #123 `#notatag` [[x#y]]\n```\n[[inside code]] #nope\n```\n- [x] done ^blk1\n- [ ] todo\n%% [[hidden]] %%\n";
        let meta = parse_note(text);
        assert_eq!(meta.aliases, vec!["Foo", "Bar"]);
        let tags = meta.tag_names();
        assert_eq!(tags, vec!["alpha", "beta", "gamma"]);
        let targets: Vec<_> = meta.links.iter().map(|l| (l.target.as_str(), l.embed)).collect();
        assert_eq!(
            targets,
            vec![
                ("Other Note", false),
                ("img.png", true),
                ("Some Note.md", false),
                ("x", false)
            ]
        );
        assert_eq!(meta.links[0].alias, "alias");
        assert_eq!(meta.links[0].subpath, "#Sec");
        assert_eq!(meta.links[2].subpath, "#x");
        assert_eq!(meta.headings.len(), 1);
        assert_eq!(meta.tasks_total, 2);
        assert_eq!(meta.tasks_done, 1);
        assert_eq!(meta.block_ids, vec![("blk1".to_string(), 11)]);
        assert_eq!(find_heading_line(&meta, "#Title"), Some(4));
    }

    #[test]
    fn frontmatter_split_handles_missing_close() {
        assert!(split_frontmatter("---\na: 1\n").is_none());
        let (yaml, body, lines) = split_frontmatter("---\na: 1\n---\nbody").unwrap();
        assert_eq!(yaml, "a: 1\n");
        assert_eq!(body, "body");
        assert_eq!(lines, 3);
    }

    #[test]
    fn section_range_finds_heading_block() {
        let text = "# A\nx\n## B\ny\n# C\nz";
        let meta = parse_note(text);
        assert_eq!(section_range(text, &meta, "#B"), Some((2, 4)));
        assert_eq!(section_range(text, &meta, "#A"), Some((0, 4)));
    }
}
