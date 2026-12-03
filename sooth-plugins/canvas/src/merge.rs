use serde_json::{Map, Value};
use sooth_api::MergeOutcome;

use crate::i18n::{tf, tn};
use crate::model::Canvas;

type Items = Vec<Map<String, Value>>;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stats {
    pub same: usize,
    pub ours_only: usize,
    pub theirs_only: usize,
    pub theirs_changed: usize,
    pub kept_ours: usize,
    pub removed: usize,
    pub dropped_edges: usize,
}

impl Stats {
    fn add(&mut self, other: Stats) {
        self.same += other.same;
        self.ours_only += other.ours_only;
        self.theirs_only += other.theirs_only;
        self.theirs_changed += other.theirs_changed;
        self.kept_ours += other.kept_ours;
        self.removed += other.removed;
        self.dropped_edges += other.dropped_edges;
    }

    pub fn summary(&self) -> String {
        let mut parts = vec![tn("canvas.merge.same", self.same as u64, &[])];
        if self.ours_only > 0 {
            parts.push(tf("canvas.merge.ours_only", &[("count", &self.ours_only)]));
        }
        if self.theirs_only > 0 {
            parts.push(tf("canvas.merge.theirs_only", &[("count", &self.theirs_only)]));
        }
        if self.theirs_changed > 0 {
            parts.push(tn("canvas.merge.theirs_changed", self.theirs_changed as u64, &[]));
        }
        if self.kept_ours > 0 {
            parts.push(tn("canvas.merge.kept_ours", self.kept_ours as u64, &[]));
        }
        if self.removed > 0 {
            parts.push(tn("canvas.merge.removed", self.removed as u64, &[]));
        }
        if self.dropped_edges > 0 {
            parts.push(tn("canvas.merge.dropped_edges", self.dropped_edges as u64, &[]));
        }
        tf("canvas.merge.summary", &[("parts", &parts.join(", "))])
    }
}

fn id_of(map: &Map<String, Value>) -> String {
    map.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
}

pub fn merge_items(
    base: Option<&[Map<String, Value>]>,
    ours: &[Map<String, Value>],
    theirs: &[Map<String, Value>],
) -> (Vec<Map<String, Value>>, Stats) {
    let find = |list: &[Map<String, Value>], id: &str| list.iter().find(|m| id_of(m) == id).cloned();
    let base = base.unwrap_or(&[]);
    let mut stats = Stats::default();
    let mut result: Vec<Map<String, Value>> = Vec::new();
    for item in ours {
        let id = id_of(item);
        let original = find(base, &id);
        match find(theirs, &id) {
            Some(other) if other == *item => {
                stats.same += 1;
                result.push(item.clone());
            }
            Some(other) => {
                if original.as_ref() == Some(item) {
                    stats.theirs_changed += 1;
                    result.push(other);
                } else {
                    stats.kept_ours += 1;
                    result.push(item.clone());
                }
            }
            None => {
                if original.as_ref() == Some(item) {
                    stats.removed += 1;
                } else {
                    stats.ours_only += 1;
                    result.push(item.clone());
                }
            }
        }
    }
    for (position, item) in theirs.iter().enumerate() {
        let id = id_of(item);
        if ours.iter().any(|m| id_of(m) == id) {
            continue;
        }
        if find(base, &id).as_ref() == Some(item) {
            stats.removed += 1;
            continue;
        }
        stats.theirs_only += 1;
        let predecessor = theirs[..position]
            .iter()
            .rev()
            .find_map(|candidate| result.iter().position(|m| id_of(m) == id_of(candidate)));
        let insert_at = match predecessor {
            Some(index) => index + 1,
            None if position == 0 => 0,
            None => result.len(),
        };
        result.insert(insert_at, item.clone());
    }
    (result, stats)
}

pub fn merge_canvas(base: Option<&Canvas>, ours: &Canvas, theirs: &Canvas) -> (Canvas, Stats) {
    let maps = |canvas: &Canvas| -> (Items, Items) {
        (
            canvas.nodes.iter().map(|n| n.map.clone()).collect(),
            canvas.edges.iter().map(|e| e.map.clone()).collect(),
        )
    };
    let (ours_nodes, ours_edges) = maps(ours);
    let (theirs_nodes, theirs_edges) = maps(theirs);
    let base_maps = base.map(maps);
    let (nodes, mut stats) = merge_items(base_maps.as_ref().map(|b| b.0.as_slice()), &ours_nodes, &theirs_nodes);
    let (edges, edge_stats) = merge_items(base_maps.as_ref().map(|b| b.1.as_slice()), &ours_edges, &theirs_edges);
    stats.add(edge_stats);
    let ids: Vec<String> = nodes.iter().map(id_of).collect();
    let endpoint =
        |edge: &Map<String, Value>, key: &str| edge.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let before = edges.len();
    let edges: Vec<Map<String, Value>> = edges
        .into_iter()
        .filter(|e| ids.contains(&endpoint(e, "fromNode")) && ids.contains(&endpoint(e, "toNode")))
        .collect();
    stats.dropped_edges = before - edges.len();
    let mut merged = ours.clone();
    merged.nodes = nodes.into_iter().map(|map| crate::model::Node { map }).collect();
    merged.edges = edges.into_iter().map(|map| crate::model::Edge { map }).collect();
    (merged, stats)
}

pub fn merge_bytes(base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Result<MergeOutcome, String> {
    let ours =
        Canvas::parse(&String::from_utf8_lossy(ours)).map_err(|e| tf("canvas.merge.ours_invalid", &[("error", &e)]))?;
    let theirs = Canvas::parse(&String::from_utf8_lossy(theirs))
        .map_err(|e| tf("canvas.merge.theirs_invalid", &[("error", &e)]))?;
    let base = base.and_then(|b| Canvas::parse(&String::from_utf8_lossy(b)).ok());
    let (merged, stats) = merge_canvas(base.as_ref(), &ours, &theirs);
    Ok(MergeOutcome {
        data: merged.serialize().into_bytes(),
        summary: stats.summary(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":60},{"id":"b","type":"text","text":"B","x":200,"y":0,"width":100,"height":60}],"edges":[{"id":"e1","fromNode":"a","toNode":"b"}],"custom":1}"#;

    #[test]
    fn union_and_changes() {
        let ours = r#"{"nodes":[{"id":"a","type":"text","text":"A editado","x":0,"y":0,"width":100,"height":60},{"id":"b","type":"text","text":"B","x":200,"y":0,"width":100,"height":60},{"id":"c","type":"text","text":"C","x":0,"y":200,"width":100,"height":60}],"edges":[{"id":"e1","fromNode":"a","toNode":"b"}],"custom":1}"#;
        let theirs = r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":60},{"id":"b","type":"text","text":"B remoto","x":200,"y":0,"width":100,"height":60},{"id":"d","type":"text","text":"D","x":400,"y":0,"width":100,"height":60}],"edges":[{"id":"e1","fromNode":"a","toNode":"b"},{"id":"e2","fromNode":"b","toNode":"d"}]}"#;
        let outcome = merge_bytes(Some(BASE.as_bytes()), ours.as_bytes(), theirs.as_bytes()).unwrap();
        let text = String::from_utf8(outcome.data).unwrap();
        assert!(text.contains("\n\t\"nodes\""));
        let merged = Canvas::parse(&text).unwrap();
        let texts: Vec<String> = merged.nodes.iter().map(|n| n.text()).collect();
        assert_eq!(texts, vec!["A editado", "B remoto", "D", "C"]);
        assert_eq!(merged.edges.len(), 2);
        assert!(merged.extra.contains_key("custom"));
    }

    #[test]
    fn deletions_and_dangling_edges() {
        let ours = r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":60}],"edges":[]}"#;
        let theirs = BASE;
        let (merged, stats) = merge_canvas(
            Some(&Canvas::parse(BASE).unwrap()),
            &Canvas::parse(ours).unwrap(),
            &Canvas::parse(theirs).unwrap(),
        );
        assert_eq!(merged.nodes.len(), 1);
        assert_eq!(merged.edges.len(), 0);
        assert_eq!(stats.removed, 2);
    }

    #[test]
    fn conflicting_change_keeps_ours() {
        let ours =
            r#"{"nodes":[{"id":"a","type":"text","text":"mine","x":0,"y":0,"width":100,"height":60}],"edges":[]}"#;
        let theirs =
            r#"{"nodes":[{"id":"a","type":"text","text":"theirs","x":0,"y":0,"width":100,"height":60}],"edges":[]}"#;
        let (merged, stats) = merge_canvas(None, &Canvas::parse(ours).unwrap(), &Canvas::parse(theirs).unwrap());
        assert_eq!(merged.nodes[0].text(), "mine");
        assert_eq!(stats.kept_ours, 1);
    }
}
