use std::borrow::Cow;

use crate::Vault;
use crate::parse::{LineKind, LineScanner};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<String>,
    pub excluded: Vec<String>,
    pub tags: Vec<String>,
    pub paths: Vec<String>,
    pub files: Vec<String>,
    pub case_sensitive: bool,
}

#[derive(Clone, Debug)]
pub struct LineMatch {
    pub line: usize,
    pub text: String,
    pub ranges: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub path: String,
    pub name_match: bool,
    pub lines: Vec<LineMatch>,
    pub total: usize,
}

fn tokens(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in input.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                if !quoted && !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub fn parse_query(input: &str) -> Query {
    let mut query = Query::default();
    for token in tokens(input) {
        if let Some(rest) = token.strip_prefix("tag:") {
            query.tags.push(rest.trim_start_matches('#').to_lowercase());
        } else if let Some(rest) = token.strip_prefix("path:") {
            query.paths.push(rest.to_lowercase());
        } else if let Some(rest) = token.strip_prefix("file:") {
            query.files.push(rest.to_lowercase());
        } else if token == "match-case:" || token == "case:" {
            query.case_sensitive = true;
        } else if let Some(rest) = token.strip_prefix('-').filter(|r| !r.is_empty()) {
            query.excluded.push(rest.to_lowercase());
        } else if token.starts_with('#') && token.len() > 1 {
            query.tags.push(token[1..].to_lowercase());
        } else {
            query.terms.push(token);
        }
    }
    query
}

fn find_all(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let begin = start + pos;
        out.push((begin, begin + needle.len()));
        start = begin + needle.len();
    }
    out
}

fn lowercase_preserving(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
            continue;
        }
        let mut lower = c.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(l), None) if l.len_utf8() == c.len_utf8() => out.push(l),
            _ => out.push(c),
        }
    }
    out
}

impl Vault {
    pub fn search(&self, input: &str, limit: usize) -> Vec<SearchHit> {
        let query = parse_query(input);
        if query.terms.is_empty() && query.tags.is_empty() && query.paths.is_empty() && query.files.is_empty() {
            return Vec::new();
        }
        let terms: Vec<String> = if query.case_sensitive {
            query.terms.clone()
        } else {
            query.terms.iter().map(|t| lowercase_preserving(t)).collect()
        };
        let name_terms: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let paths = self.notes_sorted();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
        let chunk = paths.len().div_ceil(workers).max(256);
        let mut hits: Vec<SearchHit> = std::thread::scope(|scope| {
            let handles: Vec<_> = paths
                .chunks(chunk)
                .map(|part| {
                    let (query, terms, name_terms) = (&query, &terms, &name_terms);
                    scope.spawn(move || {
                        part.iter()
                            .filter_map(|path| self.match_note(path, query, terms, name_terms))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap_or_default())
                .collect()
        });
        hits.sort_by(|a, b| {
            b.name_match
                .cmp(&a.name_match)
                .then(b.total.cmp(&a.total))
                .then(a.path.cmp(&b.path))
        });
        hits.truncate(limit);
        hits
    }

    fn match_note(&self, path: &str, query: &Query, terms: &[String], name_terms: &[String]) -> Option<SearchHit> {
        let note = &self.notes[path];
        let lower_path = path.to_lowercase();
        let name = crate::stem_of(path).to_lowercase();
        if !query.paths.iter().all(|p| lower_path.contains(p.as_str())) {
            return None;
        }
        if !query.files.iter().all(|f| name.contains(f.as_str())) {
            return None;
        }
        if !query.tags.is_empty() {
            let note_tags: Vec<String> = note.meta.tags.iter().map(|t| t.name.to_lowercase()).collect();
            let all = query.tags.iter().all(|wanted| {
                note_tags
                    .iter()
                    .any(|t| t == wanted || t.starts_with(&format!("{wanted}/")))
            });
            if !all {
                return None;
            }
        }
        let haystack: Cow<str> = if query.case_sensitive {
            Cow::Borrowed(&note.content)
        } else {
            Cow::Owned(lowercase_preserving(&note.content))
        };
        if query.excluded.iter().any(|e| haystack.contains(e.as_str())) {
            return None;
        }
        let name_match = !terms.is_empty() && name_terms.iter().all(|t| name.contains(t.as_str()));
        let content_match = terms
            .iter()
            .zip(name_terms)
            .all(|(t, n)| haystack.contains(t.as_str()) || name.contains(n.as_str()));
        if !content_match {
            return None;
        }
        let mut lines = Vec::new();
        let mut total = 0;
        if !terms.is_empty() {
            for (line_no, line, kind) in LineScanner::new(&note.content, 0) {
                let _ = matches!(kind, LineKind::Text);
                let offset = line.as_ptr() as usize - note.content.as_ptr() as usize;
                let compare = &haystack[offset..offset + line.len()];
                let mut ranges = Vec::new();
                for term in terms {
                    ranges.extend(find_all(compare, term));
                }
                if ranges.is_empty() {
                    continue;
                }
                ranges.sort();
                total += ranges.len();
                if lines.len() < 6 {
                    lines.push(LineMatch {
                        line: line_no,
                        text: line.to_string(),
                        ranges,
                    });
                }
            }
        } else if let Some(tag_line) = note
            .meta
            .tags
            .iter()
            .find(|t| query.tags.iter().any(|q| t.name.to_lowercase().starts_with(q.as_str())))
        {
            let text = note.content.lines().nth(tag_line.line).unwrap_or_default().to_string();
            total = 1;
            lines.push(LineMatch {
                line: tag_line.line,
                text,
                ranges: Vec::new(),
            });
        }
        Some(SearchHit {
            path: path.to_string(),
            name_match,
            lines,
            total,
        })
    }
}

pub fn fuzzy_score(candidate: &str, pattern: &str) -> Option<i64> {
    if pattern.is_empty() {
        return Some(0);
    }
    let candidate_lower: Vec<char> = candidate.to_lowercase().chars().collect();
    let pattern_lower: Vec<char> = pattern.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if pattern_lower.is_empty() {
        return Some(0);
    }
    let joined: String = candidate_lower.iter().collect();
    let pattern_joined: String = pattern.to_lowercase();
    if let Some(pos) = joined.find(pattern_joined.trim()) {
        let boundary = pos == 0 || !candidate_lower[joined[..pos].chars().count() - 1].is_alphanumeric();
        return Some(10_000 - pos as i64 * 3 - candidate_lower.len() as i64 + if boundary { 2_000 } else { 0 });
    }
    let mut score = 0i64;
    let mut index = 0usize;
    let mut previous: Option<usize> = None;
    for wanted in pattern_lower {
        let mut found = None;
        while index < candidate_lower.len() {
            if candidate_lower[index] == wanted {
                found = Some(index);
                index += 1;
                break;
            }
            index += 1;
        }
        let position = found?;
        score += 10;
        if previous.is_some_and(|p| p + 1 == position) {
            score += 15;
        }
        if position == 0 || !candidate_lower[position - 1].is_alphanumeric() {
            score += 20;
        }
        previous = Some(position);
    }
    Some(score - candidate_lower.len() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_operators() {
        let query = parse_query(r#"foo "bar baz" tag:#x path:daily -nope #y"#);
        assert_eq!(query.terms, vec!["foo", "bar baz"]);
        assert_eq!(query.tags, vec!["x", "y"]);
        assert_eq!(query.paths, vec!["daily"]);
        assert_eq!(query.excluded, vec!["nope"]);
    }

    #[test]
    fn fuzzy_prefers_contiguous() {
        let a = fuzzy_score("Daily Notes/2026-11-26", "2026").unwrap();
        let b = fuzzy_score("Projects/x2y0z2w6", "2026").unwrap();
        assert!(a > b);
        assert!(fuzzy_score("abc", "xyz").is_none());
    }
}
