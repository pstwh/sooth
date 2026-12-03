use std::collections::{HashMap, HashSet};
use std::path::Path;

use sooth_api::MergeOutcome;

use crate::document::{Document, Format};
use crate::i18n::{tf, tn};
use crate::scene::Element;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stats {
    pub same: usize,
    pub ours_only: usize,
    pub theirs_only: usize,
    pub ours_changed: usize,
    pub theirs_changed: usize,
    pub both_changed: usize,
    pub removed: usize,
}

impl Stats {
    pub fn summary(&self) -> String {
        let mut parts = vec![tn("excalidraw.merge.same", self.same as u64, &[])];
        if self.ours_only > 0 {
            parts.push(tf("excalidraw.merge.ours_only", &[("count", &self.ours_only)]));
        }
        if self.theirs_only > 0 {
            parts.push(tf("excalidraw.merge.theirs_only", &[("count", &self.theirs_only)]));
        }
        if self.ours_changed > 0 {
            parts.push(tn("excalidraw.merge.ours_changed", self.ours_changed as u64, &[]));
        }
        if self.theirs_changed > 0 {
            parts.push(tn("excalidraw.merge.theirs_changed", self.theirs_changed as u64, &[]));
        }
        if self.both_changed > 0 {
            parts.push(tn("excalidraw.merge.both_changed", self.both_changed as u64, &[]));
        }
        if self.removed > 0 {
            parts.push(tn("excalidraw.merge.removed", self.removed as u64, &[]));
        }
        tf("excalidraw.merge.summary", &[("parts", &parts.join(", "))])
    }
}

fn newer<'a>(a: &'a Element, b: &'a Element) -> &'a Element {
    let b_wins = b.version > a.version || (b.version == a.version && b.version_nonce < a.version_nonce);
    if b_wins { b } else { a }
}

fn uses_compression(content: &str) -> bool {
    content.contains("```compressed-json") || !content.contains("```json")
}

pub fn merge_elements(base: Option<&[Element]>, ours: &[Element], theirs: &[Element]) -> (Vec<Element>, Stats) {
    let base_map: HashMap<&str, &Element> = base.unwrap_or(&[]).iter().map(|e| (e.id.as_str(), e)).collect();
    let theirs_map: HashMap<&str, &Element> = theirs.iter().map(|e| (e.id.as_str(), e)).collect();
    let ours_ids: HashSet<&str> = ours.iter().map(|e| e.id.as_str()).collect();
    let mut stats = Stats::default();
    let mut result: Vec<Element> = Vec::with_capacity(ours.len() + theirs.len());
    for element in ours {
        match theirs_map.get(element.id.as_str()) {
            Some(other) => {
                let identical = element.version == other.version && element.version_nonce == other.version_nonce;
                if identical {
                    stats.same += 1;
                } else {
                    match base_map.get(element.id.as_str()) {
                        Some(original) if original.version == element.version => stats.theirs_changed += 1,
                        Some(original) if original.version == other.version => stats.ours_changed += 1,
                        _ => stats.both_changed += 1,
                    }
                }
                result.push(newer(element, other).clone());
            }
            None => match base_map.get(element.id.as_str()) {
                Some(original) if original.version == element.version => stats.removed += 1,
                _ => {
                    stats.ours_only += 1;
                    result.push(element.clone());
                }
            },
        }
    }
    for (position, element) in theirs.iter().enumerate() {
        if ours_ids.contains(element.id.as_str()) {
            continue;
        }
        if let Some(original) = base_map.get(element.id.as_str())
            && original.version == element.version
        {
            stats.removed += 1;
            continue;
        }
        stats.theirs_only += 1;
        let predecessor = theirs[..position]
            .iter()
            .rev()
            .find_map(|candidate| result.iter().position(|e| e.id == candidate.id));
        let insert_at = match predecessor {
            Some(index) => index + 1,
            None if position == 0 => 0,
            None => result.len(),
        };
        result.insert(insert_at, element.clone());
    }
    (result, stats)
}

fn union_pairs(ours: &mut Vec<(String, String)>, theirs: &[(String, String)]) {
    for (id, value) in theirs {
        if !ours.iter().any(|(existing, _)| existing == id) {
            ours.push((id.clone(), value.clone()));
        }
    }
}

pub fn merge_documents(path: &Path, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Result<MergeOutcome, String> {
    let format = Format::for_path(path);
    let ours_text = String::from_utf8_lossy(ours).to_string();
    let theirs_text = String::from_utf8_lossy(theirs).to_string();
    let mut merged =
        Document::parse(&ours_text, format).map_err(|e| tf("excalidraw.merge.ours_invalid", &[("error", &e)]))?;
    let other =
        Document::parse(&theirs_text, format).map_err(|e| tf("excalidraw.merge.theirs_invalid", &[("error", &e)]))?;
    let original = base.and_then(|b| Document::parse(&String::from_utf8_lossy(b), format).ok());
    let (elements, stats) = merge_elements(
        original.as_ref().map(|d| d.scene.elements.as_slice()),
        &merged.scene.elements,
        &other.scene.elements,
    );
    merged.scene.elements = elements;
    for (key, value) in &other.scene.files {
        if !merged.scene.files.contains_key(key) {
            merged.scene.files.insert(key.clone(), value.clone());
        }
    }
    union_pairs(&mut merged.element_links, &other.element_links);
    union_pairs(&mut merged.embedded, &other.embedded);
    let data = merged.serialize(uses_compression(&ours_text));
    Ok(MergeOutcome {
        data: data.into_bytes(),
        summary: stats.summary(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Random, Scene, Style, new_element};

    fn element(id: &str, x: f64, version: i64, nonce: i64) -> Element {
        let mut random = Random::new();
        let mut e = new_element("rectangle", x, 0.0, &Style::default(), &mut random);
        e.id = id.into();
        e.version = version;
        e.version_nonce = nonce;
        e
    }

    fn markdown(elements: Vec<Element>) -> Vec<u8> {
        let mut document = Document::empty(Format::Markdown);
        document.scene = Scene {
            elements,
            ..Scene::default()
        };
        document.serialize(true).into_bytes()
    }

    #[test]
    fn divergent_edits_keep_both_shapes_and_newest_move() {
        let base = vec![element("shared", 0.0, 1, 5), element("gone", 50.0, 1, 5)];
        let ours = vec![
            element("shared", 10.0, 2, 7),
            element("gone", 50.0, 1, 5),
            element("mine", 100.0, 1, 1),
        ];
        let theirs = vec![element("shared", 20.0, 3, 9), element("theirs", 200.0, 1, 1)];
        let path = Path::new("Drawing.excalidraw.md");
        let outcome = merge_documents(path, Some(&markdown(base)), &markdown(ours), &markdown(theirs)).unwrap();
        let text = String::from_utf8(outcome.data).unwrap();
        assert!(text.contains("```compressed-json"));
        let merged = Document::parse(&text, Format::Markdown).unwrap();
        let ids: Vec<&str> = merged.scene.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["shared", "theirs", "mine"]);
        assert_eq!(merged.scene.find("shared").unwrap().x, 20.0);
        assert!(outcome.summary.starts_with("Merged:"));
        assert!(outcome.summary.contains("1 deleted"));
    }

    #[test]
    fn deletion_kept_only_when_unchanged() {
        let base = vec![element("a", 0.0, 1, 1)];
        let ours = vec![element("a", 5.0, 2, 1)];
        let (merged, stats) = merge_elements(Some(&base), &ours, &[]);
        assert_eq!(merged.len(), 1);
        assert_eq!(stats.ours_only, 1);
        let (merged, stats) = merge_elements(Some(&base), &base, &[]);
        assert!(merged.is_empty());
        assert_eq!(stats.removed, 1);
    }

    #[test]
    fn equal_version_lower_nonce_wins() {
        let ours = vec![element("a", 1.0, 3, 10)];
        let theirs = vec![element("a", 2.0, 3, 4)];
        let (merged, stats) = merge_elements(None, &ours, &theirs);
        assert_eq!(merged[0].x, 2.0);
        assert_eq!(stats.both_changed, 1);
    }

    #[test]
    fn json_format_roundtrip() {
        let ours = Scene {
            elements: vec![element("a", 0.0, 1, 1)],
            ..Scene::default()
        };
        let theirs = Scene {
            elements: vec![element("b", 0.0, 1, 1)],
            ..Scene::default()
        };
        let outcome = merge_documents(
            Path::new("x.excalidraw"),
            None,
            ours.to_json().as_bytes(),
            theirs.to_json().as_bytes(),
        )
        .unwrap();
        let scene: Scene = serde_json::from_slice(&outcome.data).unwrap();
        assert_eq!(scene.elements.len(), 2);
    }
}
