use std::collections::HashMap;

use sooth_api::MergeOutcome;

use crate::i18n::{tf, tn};
use crate::model::{Board, Card, Lane};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stats {
    pub same: usize,
    pub ours_only: usize,
    pub theirs_only: usize,
    pub toggled: usize,
    pub removed: usize,
    pub lanes_added: usize,
}

impl Stats {
    pub fn summary(&self) -> String {
        let mut parts = vec![tn("kanban.merge.same", self.same as u64, &[])];
        if self.ours_only > 0 {
            parts.push(tf("kanban.merge.ours_only", &[("count", &self.ours_only)]));
        }
        if self.theirs_only > 0 {
            parts.push(tf("kanban.merge.theirs_only", &[("count", &self.theirs_only)]));
        }
        if self.toggled > 0 {
            parts.push(tf("kanban.merge.toggled", &[("count", &self.toggled)]));
        }
        if self.removed > 0 {
            parts.push(tn("kanban.merge.removed", self.removed as u64, &[]));
        }
        if self.lanes_added > 0 {
            parts.push(tn("kanban.merge.lanes_added", self.lanes_added as u64, &[]));
        }
        tf("kanban.merge.summary", &[("parts", &parts.join(", "))])
    }
}

fn key(card: &Card) -> String {
    card.text.trim().to_string()
}

fn find<'a>(cards: &'a [Card], text: &str) -> Option<&'a Card> {
    cards.iter().find(|c| key(c) == text)
}

fn merge_cards(base: Option<&[Card]>, ours: &[Card], theirs: &[Card], stats: &mut Stats) -> Vec<Card> {
    let base = base.unwrap_or(&[]);
    let mut result: Vec<Card> = Vec::new();
    for card in ours {
        let text = key(card);
        let original = find(base, &text);
        match find(theirs, &text) {
            Some(other) if other.check == card.check => {
                stats.same += 1;
                result.push(card.clone());
            }
            Some(other) => {
                stats.toggled += 1;
                if original.is_some_and(|o| o.check == card.check) {
                    result.push(other.clone());
                } else {
                    result.push(card.clone());
                }
            }
            None => {
                if original.is_some_and(|o| o.check == card.check) {
                    stats.removed += 1;
                } else {
                    stats.ours_only += 1;
                    result.push(card.clone());
                }
            }
        }
    }
    for (position, card) in theirs.iter().enumerate() {
        let text = key(card);
        if find(ours, &text).is_some() {
            continue;
        }
        if find(base, &text).is_some_and(|o| o.check == card.check) {
            stats.removed += 1;
            continue;
        }
        stats.theirs_only += 1;
        let predecessor = theirs[..position]
            .iter()
            .rev()
            .find_map(|candidate| result.iter().position(|c| key(c) == key(candidate)));
        let insert_at = match predecessor {
            Some(index) => index + 1,
            None if position == 0 => 0,
            None => result.len(),
        };
        result.insert(insert_at, card.clone());
    }
    result
}

fn lane<'a>(lanes: &'a [Lane], title: &str) -> Option<&'a Lane> {
    lanes.iter().find(|l| l.title.trim() == title.trim())
}

pub fn merge_boards(base: Option<&Board>, ours: &Board, theirs: &Board) -> (Board, Stats) {
    let mut stats = Stats::default();
    let base_lanes: &[Lane] = base.map(|b| b.lanes.as_slice()).unwrap_or(&[]);
    let mut merged = ours.clone();
    for merged_lane in merged.lanes.iter_mut() {
        let title = merged_lane.title.clone();
        let original = lane(base_lanes, &title).map(|l| l.cards.as_slice());
        let other = lane(&theirs.lanes, &title).map(|l| l.cards.as_slice()).unwrap_or(&[]);
        merged_lane.cards = merge_cards(original, &merged_lane.cards, other, &mut stats);
    }
    for other in &theirs.lanes {
        if lane(&ours.lanes, &other.title).is_some() {
            continue;
        }
        if lane(base_lanes, &other.title).is_some_and(|b| b == other) {
            continue;
        }
        stats.lanes_added += 1;
        stats.theirs_only += other.cards.len();
        merged.lanes.push(other.clone());
    }
    let ours_lane_of: HashMap<String, String> = ours
        .lanes
        .iter()
        .flat_map(|l| l.cards.iter().map(move |c| (key(c), l.title.clone())))
        .collect();
    let mut placements: HashMap<String, usize> = HashMap::new();
    for (index, merged_lane) in merged.lanes.iter().enumerate() {
        for card in &merged_lane.cards {
            let text = key(card);
            let preferred = ours_lane_of.get(&text).is_some_and(|t| *t == merged_lane.title);
            if preferred || !placements.contains_key(&text) {
                placements.insert(text, index);
            }
        }
    }
    for (index, merged_lane) in merged.lanes.iter_mut().enumerate() {
        merged_lane.cards.retain(|c| placements.get(&key(c)) == Some(&index));
    }
    match (&mut merged.archive, &theirs.archive) {
        (Some(mine), Some(other)) => {
            for card in &other.cards {
                if find(&mine.cards, &key(card)).is_none() {
                    mine.cards.push(card.clone());
                }
            }
        }
        (None, Some(other)) => merged.archive = Some(other.clone()),
        _ => {}
    }
    if merged.lanes.len() != ours.lanes.len() {
        merged.sync_settings();
    }
    (merged, stats)
}

pub fn merge_bytes(base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Result<MergeOutcome, String> {
    let ours = Board::parse(&String::from_utf8_lossy(ours));
    let theirs = Board::parse(&String::from_utf8_lossy(theirs));
    let base = base.map(|b| Board::parse(&String::from_utf8_lossy(b)));
    let (merged, stats) = merge_boards(base.as_ref(), &ours, &theirs);
    Ok(MergeOutcome {
        data: merged.serialize().into_bytes(),
        summary: stats.summary(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(lanes: &[(&str, &[&str])]) -> String {
        let mut text = String::from("---\n\nkanban-plugin: board\n\n---\n\n");
        for (title, cards) in lanes {
            text.push_str(&format!("## {title}\n\n"));
            for card in *cards {
                text.push_str(card);
                text.push('\n');
            }
            text.push_str("\n\n");
        }
        text
    }

    #[test]
    fn union_moves_and_toggles() {
        let base = board(&[("A fazer", &["- [ ] um", "- [ ] dois"]), ("Feito", &[])]);
        let ours = board(&[("A fazer", &["- [ ] um", "- [ ] dois", "- [ ] meu"]), ("Feito", &[])]);
        let theirs = board(&[
            ("A fazer", &["- [x] um"]),
            ("Feito", &["- [ ] dois"]),
            ("Novo", &["- [ ] x"]),
        ]);
        let outcome = merge_bytes(Some(base.as_bytes()), ours.as_bytes(), theirs.as_bytes()).unwrap();
        let merged = Board::parse(&String::from_utf8(outcome.data).unwrap());
        let texts = |i: usize| merged.lanes[i].cards.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(0), vec!["um", "meu"]);
        assert!(merged.lanes[0].cards[0].done());
        assert_eq!(texts(1), vec!["dois"]);
        assert_eq!(merged.lanes[2].title, "Novo");
        assert!(outcome.summary.starts_with("Merged:"));
    }

    #[test]
    fn both_added_same_card_once() {
        let ours = board(&[("A", &["- [ ] igual"])]);
        let theirs = board(&[("A", &["- [ ] igual", "- [ ] outro"])]);
        let (merged, stats) = merge_boards(None, &Board::parse(&ours), &Board::parse(&theirs));
        assert_eq!(merged.lanes[0].cards.len(), 2);
        assert_eq!(stats.same, 1);
        assert_eq!(stats.theirs_only, 1);
    }

    #[test]
    fn conflicting_toggle_keeps_ours() {
        let base = board(&[("A", &["- [ ] c"])]);
        let ours = board(&[("A", &["- [x] c"])]);
        let theirs = board(&[("A", &["- [-] c"])]);
        let (merged, _) = merge_boards(Some(&Board::parse(&base)), &Board::parse(&ours), &Board::parse(&theirs));
        assert_eq!(merged.lanes[0].cards[0].check, Some('x'));
    }
}
