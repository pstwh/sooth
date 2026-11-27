use std::collections::HashSet;

use serde_json::Value;

use crate::document::{Document, Format};
use crate::scene::Element;

pub struct ProposalView {
    pub id: String,
    pub summary: String,
    pub stale: bool,
    pub document: Document,
    pub added: HashSet<String>,
    pub changed: HashSet<String>,
    pub removed: HashSet<String>,
}

fn visible(element: &Element) -> bool {
    !element.is_deleted
}

fn fingerprint(element: &Element) -> Value {
    let mut value = serde_json::to_value(element).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        for key in ["version", "versionNonce", "updated", "seed", "index", "boundElements"] {
            object.remove(key);
        }
    }
    value
}

fn owner(element: &Element) -> String {
    element
        .container()
        .map(str::to_string)
        .unwrap_or_else(|| element.id.clone())
}

pub fn build(
    current: &Document,
    id: &str,
    summary: &str,
    stale: bool,
    content: &str,
    format: Format,
) -> Option<ProposalView> {
    let document = Document::parse(content, format).ok()?;
    let mut added = HashSet::new();
    let mut changed = HashSet::new();
    let mut removed = HashSet::new();
    for proposed in document.scene.elements.iter().filter(|e| visible(e)) {
        match current.scene.find(&proposed.id).filter(|e| visible(e)) {
            None => {
                let target = owner(proposed);
                if current.scene.find(&target).is_some_and(visible) {
                    changed.insert(target);
                } else {
                    added.insert(target);
                }
            }
            Some(existing) => {
                if fingerprint(existing) != fingerprint(proposed) {
                    changed.insert(owner(proposed));
                }
            }
        }
    }
    for existing in current.scene.elements.iter().filter(|e| visible(e)) {
        if !document.scene.find(&existing.id).is_some_and(visible) {
            let target = owner(existing);
            if document.scene.find(&target).is_some_and(visible) {
                changed.insert(target);
            } else {
                removed.insert(target);
            }
        }
    }
    for id in &added {
        changed.remove(id);
    }
    Some(ProposalView {
        id: id.to_string(),
        summary: summary.to_string(),
        stale,
        document,
        added,
        changed,
        removed,
    })
}

impl ProposalView {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }

    pub fn ghosts(&self) -> Vec<Element> {
        self.document
            .scene
            .elements
            .iter()
            .filter(|e| visible(e))
            .filter(|e| {
                let target = owner(e);
                self.added.contains(&target) || self.changed.contains(&target)
            })
            .cloned()
            .collect()
    }

    pub fn bounds(&self, current: &Document) -> Option<(f64, f64, f64, f64)> {
        let mut result: Option<(f64, f64, f64, f64)> = None;
        let mut include = |b: (f64, f64, f64, f64)| {
            result = Some(match result {
                Some(r) => (r.0.min(b.0), r.1.min(b.1), r.2.max(b.2), r.3.max(b.3)),
                None => b,
            });
        };
        for id in self.added.iter().chain(&self.changed) {
            if let Some(e) = self.document.scene.find(id) {
                include(e.rotated_bounds());
            }
        }
        for id in self.removed.iter().chain(&self.changed) {
            if let Some(e) = current.scene.find(id) {
                include(e.rotated_bounds());
            }
        }
        result
    }

    pub fn description(&self) -> String {
        let mut parts = Vec::new();
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        if !self.added.is_empty() {
            parts.push(plural(self.added.len(), "novo", "novos"));
        }
        if !self.changed.is_empty() {
            parts.push(plural(self.changed.len(), "alterado", "alterados"));
        }
        if !self.removed.is_empty() {
            parts.push(plural(self.removed.len(), "removido", "removidos"));
        }
        if parts.is_empty() {
            "sem mudanças visíveis".into()
        } else {
            parts.join(", ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Random, Style, new_element};

    #[test]
    fn classifies_changes_per_element() {
        let mut random = Random::new();
        let mut current = Document::empty(Format::Json);
        let keep = new_element("rectangle", 0.0, 0.0, &Style::default(), &mut random);
        let moved = new_element("ellipse", 100.0, 0.0, &Style::default(), &mut random);
        let gone = new_element("diamond", 200.0, 0.0, &Style::default(), &mut random);
        current.scene.elements = vec![keep.clone(), moved.clone(), gone.clone()];
        let mut proposed = current.scene.clone();
        proposed.elements.retain(|e| e.id != gone.id);
        proposed.find_mut(&moved.id).unwrap().x = 150.0;
        let fresh = new_element("rectangle", 0.0, 300.0, &Style::default(), &mut random);
        proposed.elements.push(fresh.clone());
        let content = proposed.to_json();
        let view = build(&current, "p", "teste", false, &content, Format::Json).unwrap();
        assert!(view.added.contains(&fresh.id));
        assert!(view.changed.contains(&moved.id));
        assert!(view.removed.contains(&gone.id));
        assert!(!view.changed.contains(&keep.id));
        assert_eq!(view.description(), "1 novo, 1 alterado, 1 removido");
    }
}
