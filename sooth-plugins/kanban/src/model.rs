use serde_json::Value;

pub const SETTINGS_MARKER: &str = "%% kanban:settings";
pub const ARCHIVE_MARKER: &str = "***";
pub const COMPLETE_MARKER: &str = "**Complete**";

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub check: Option<char>,
    pub text: String,
}

impl Card {
    pub fn new(text: &str) -> Self {
        Self {
            check: Some(' '),
            text: text.trim().to_string(),
        }
    }

    pub fn done(&self) -> bool {
        self.check.is_some_and(|c| c != ' ')
    }

    pub fn set_done(&mut self, done: bool) {
        if self.check.is_some() || done {
            self.check = Some(if done { 'x' } else { ' ' });
        }
    }

    fn to_markdown(&self) -> String {
        let text = self.text.trim().replace("\r\n", "\n").replace('\n', "\n    ");
        match self.check {
            Some(c) => format!("- [{c}] {text}"),
            None => format!("- {text}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub title: String,
    pub complete: bool,
    pub cards: Vec<Card>,
    pub extra: Vec<String>,
}

impl Lane {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_string(),
            complete: false,
            cards: Vec::new(),
            extra: Vec::new(),
        }
    }

    fn to_markdown(&self) -> String {
        let mut lines = vec![format!("## {}", self.title), String::new()];
        if self.complete {
            lines.push(COMPLETE_MARKER.to_string());
        }
        lines.extend(self.cards.iter().map(Card::to_markdown));
        lines.extend(self.extra.iter().cloned());
        lines.extend([String::new(), String::new(), String::new()]);
        lines.join("\n")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    pub title: String,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub raw: String,
    pub value: Option<Value>,
}

impl Settings {
    pub fn default_for(lanes: usize) -> Self {
        let mut settings = Self {
            raw: String::new(),
            value: Some(serde_json::json!({ "kanban-plugin": "board" })),
        };
        settings.sync_lanes(lanes, true);
        settings
    }

    fn regenerate(&mut self) {
        if let Some(value) = &self.value {
            self.raw = format!(
                "{SETTINGS_MARKER}\n```\n{}\n```\n%%",
                serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
            );
        }
    }

    pub fn sync_lanes(&mut self, lanes: usize, force: bool) {
        let Some(Value::Object(map)) = &mut self.value else {
            return;
        };
        let current = map.get("list-collapse").and_then(Value::as_array).map(Vec::len);
        if current == Some(lanes) && !force {
            return;
        }
        let mut list: Vec<Value> = map
            .get("list-collapse")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.resize(lanes, Value::Bool(false));
        map.insert("list-collapse".into(), Value::Array(list));
        self.regenerate();
    }

    pub fn collapsed(&self, lane: usize) -> bool {
        self.value
            .as_ref()
            .and_then(|v| v.get("list-collapse"))
            .and_then(Value::as_array)
            .and_then(|list| list.get(lane))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_collapsed(&mut self, lane: usize, lanes: usize, collapsed: bool) {
        self.sync_lanes(lanes, false);
        if let Some(Value::Object(map)) = &mut self.value
            && let Some(Value::Array(list)) = map.get_mut("list-collapse")
            && let Some(slot) = list.get_mut(lane)
        {
            *slot = Value::Bool(collapsed);
        }
        self.regenerate();
    }

    pub fn move_lane(&mut self, from: usize, to: usize, lanes: usize) {
        self.sync_lanes(lanes, false);
        if let Some(Value::Object(map)) = &mut self.value
            && let Some(Value::Array(list)) = map.get_mut("list-collapse")
            && from < list.len()
            && to < list.len()
        {
            let item = list.remove(from);
            list.insert(to, item);
            self.regenerate();
        }
    }

    pub fn remove_lane(&mut self, index: usize, lanes: usize) {
        self.sync_lanes(lanes, false);
        if let Some(Value::Object(map)) = &mut self.value
            && let Some(Value::Array(list)) = map.get_mut("list-collapse")
            && index < list.len()
        {
            list.remove(index);
            self.regenerate();
        }
    }

    fn parse(raw: &str) -> Self {
        let value = raw.find("```").and_then(|start| {
            let after = &raw[start + 3..];
            let after = after.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
            let end = after.find("```")?;
            serde_json::from_str::<Value>(after[..end].trim()).ok()
        });
        Self {
            raw: raw.to_string(),
            value,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub prefix: String,
    pub lanes: Vec<Lane>,
    pub archive: Option<Archive>,
    pub settings: Option<Settings>,
}

fn parse_item(line: &str) -> Option<Card> {
    let rest = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))?;
    let bytes: Vec<char> = rest.chars().take(3).collect();
    if bytes.len() >= 3 && bytes[0] == '[' && bytes[2] == ']' {
        let check = bytes[1];
        let skip: usize = bytes.iter().map(|c| c.len_utf8()).sum();
        let text = rest[skip..].strip_prefix(' ').unwrap_or(&rest[skip..]);
        return Some(Card {
            check: Some(check),
            text: text.to_string(),
        });
    }
    Some(Card {
        check: None,
        text: rest.to_string(),
    })
}

fn strip_indent(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix("    ") {
        rest
    } else if let Some(rest) = line.strip_prefix('\t') {
        rest
    } else {
        line.trim_start()
    }
}

pub fn has_kanban_frontmatter(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("---") else {
        return false;
    };
    let end = rest.find("\n---").unwrap_or(rest.len());
    rest[..end]
        .lines()
        .any(|l| l.trim_start().starts_with("kanban-plugin:"))
}

impl Board {
    pub fn parse(text: &str) -> Board {
        let (body, settings) = match text.rfind(SETTINGS_MARKER) {
            Some(pos) => (&text[..pos], Some(Settings::parse(&text[pos..]))),
            None => (text, None),
        };
        let mut start = None;
        let mut offset = 0;
        let mut in_frontmatter = false;
        for (index, line) in body.split_inclusive('\n').enumerate() {
            let trimmed = line.trim_end_matches(['\n', '\r']);
            if index == 0 && trimmed == "---" {
                in_frontmatter = true;
            } else if in_frontmatter && trimmed == "---" {
                in_frontmatter = false;
            } else if !in_frontmatter && (trimmed.starts_with("## ") || trimmed == ARCHIVE_MARKER) {
                start = Some(offset);
                break;
            }
            offset += line.len();
        }
        let start = start.unwrap_or(body.len());
        let prefix = body[..start].to_string();
        let mut lanes: Vec<Lane> = Vec::new();
        let mut archive: Option<Archive> = None;
        let mut in_archive = false;
        let mut current_is_archive = false;
        for line in body[start..].lines() {
            let trimmed_end = line.trim_end();
            if trimmed_end == ARCHIVE_MARKER {
                in_archive = true;
                continue;
            }
            if let Some(title) = trimmed_end.strip_prefix("## ") {
                if in_archive {
                    archive = Some(Archive {
                        title: title.to_string(),
                        cards: Vec::new(),
                    });
                    current_is_archive = true;
                } else {
                    lanes.push(Lane::new(title));
                    current_is_archive = false;
                }
                continue;
            }
            if trimmed_end.is_empty() {
                continue;
            }
            let cards: Option<&mut Vec<Card>> = if current_is_archive {
                archive.as_mut().map(|a| &mut a.cards)
            } else {
                lanes.last_mut().map(|l| &mut l.cards)
            };
            let Some(cards) = cards else {
                continue;
            };
            if line.starts_with([' ', '\t'])
                && let Some(card) = cards.last_mut()
            {
                card.text.push('\n');
                card.text.push_str(strip_indent(trimmed_end));
                continue;
            }
            if let Some(card) = parse_item(trimmed_end) {
                cards.push(card);
                continue;
            }
            if !current_is_archive && let Some(lane) = lanes.last_mut() {
                if trimmed_end.trim() == COMPLETE_MARKER {
                    lane.complete = true;
                } else {
                    lane.extra.push(trimmed_end.to_string());
                }
            }
        }
        Board {
            prefix,
            lanes,
            archive,
            settings,
        }
    }

    pub fn serialize(&self) -> String {
        let mut out = self.prefix.clone();
        for lane in &self.lanes {
            out.push_str(&lane.to_markdown());
        }
        if let Some(archive) = &self.archive
            && !archive.cards.is_empty()
        {
            let mut lines = vec![
                ARCHIVE_MARKER.to_string(),
                String::new(),
                format!("## {}", archive.title),
                String::new(),
            ];
            lines.extend(archive.cards.iter().map(Card::to_markdown));
            out.push_str(&lines.join("\n"));
        }
        if let Some(settings) = &self.settings {
            out.push_str("\n\n");
            out.push_str(&settings.raw);
        }
        out
    }

    pub fn new_board(lanes: &[(&str, bool)]) -> Board {
        Board {
            prefix: "---\n\nkanban-plugin: board\n\n---\n\n".into(),
            lanes: lanes
                .iter()
                .map(|(title, complete)| Lane {
                    complete: *complete,
                    ..Lane::new(title)
                })
                .collect(),
            archive: None,
            settings: Some(Settings::default_for(lanes.len())),
        }
    }

    pub fn sync_settings(&mut self) {
        let count = self.lanes.len();
        if let Some(settings) = &mut self.settings {
            settings.sync_lanes(count, false);
        }
    }

    pub fn move_card(&mut self, from: (usize, usize), to_lane: usize, to_index: usize) -> bool {
        if from.0 >= self.lanes.len() || to_lane >= self.lanes.len() || from.1 >= self.lanes[from.0].cards.len() {
            return false;
        }
        let mut card = self.lanes[from.0].cards.remove(from.1);
        let mut index = to_index;
        if from.0 == to_lane && from.1 < to_index {
            index -= 1;
        }
        let index = index.min(self.lanes[to_lane].cards.len());
        if from.0 != to_lane {
            if self.lanes[to_lane].complete {
                card.set_done(true);
            } else if self.lanes[from.0].complete {
                card.set_done(false);
            }
        }
        self.lanes[to_lane].cards.insert(index, card);
        true
    }

    pub fn move_lane(&mut self, from: usize, to: usize) -> bool {
        if from >= self.lanes.len() || to > self.lanes.len() || from == to {
            return false;
        }
        let lane = self.lanes.remove(from);
        let target = if from < to { to - 1 } else { to };
        let target = target.min(self.lanes.len());
        self.lanes.insert(target, lane);
        let count = self.lanes.len();
        if let Some(settings) = &mut self.settings {
            settings.move_lane(from, target, count);
        }
        true
    }

    pub fn archive_card(&mut self, lane: usize, index: usize) {
        if lane >= self.lanes.len() || index >= self.lanes[lane].cards.len() {
            return;
        }
        let card = self.lanes[lane].cards.remove(index);
        self.archive
            .get_or_insert_with(|| Archive {
                title: "Archive".into(),
                cards: Vec::new(),
            })
            .cards
            .push(card);
    }

    pub fn remove_lane(&mut self, index: usize) {
        if index >= self.lanes.len() {
            return;
        }
        let count = self.lanes.len();
        self.lanes.remove(index);
        if let Some(settings) = &mut self.settings {
            settings.remove_lane(index, count);
        }
    }

    pub fn add_lane(&mut self, title: &str) {
        self.lanes.push(Lane::new(title));
        self.sync_settings();
    }

    pub fn total_cards(&self) -> usize {
        self.lanes.iter().map(|l| l.cards.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Option<String> {
        let original = std::fs::read_to_string(std::env::var_os("SOOTH_KANBAN_SAMPLE")?).ok()?;
        let dir = std::env::temp_dir().join(format!("sooth-kanban-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let copy = dir.join("Kanban.md");
        std::fs::write(&copy, &original).ok()?;
        let text = std::fs::read_to_string(&copy).ok();
        let _ = std::fs::remove_dir_all(&dir);
        text
    }

    #[test]
    fn real_sample_roundtrips_byte_for_byte() {
        let Some(text) = sample() else {
            return;
        };
        let board = Board::parse(&text);
        assert_eq!(board.lanes.len(), 6);
        assert_eq!(board.lanes[1].cards.len(), 3);
        assert!(board.lanes[4].complete);
        assert!(board.lanes[5].complete);
        assert!(board.lanes[5].cards.last().is_some_and(Card::done));
        assert!(board.settings.as_ref().and_then(|s| s.value.as_ref()).is_some());
        assert_eq!(board.serialize(), text);
    }

    const SYNTHETIC: &str = "---\n\nkanban-plugin: board\n\n---\n\n## A fazer\n\n- [ ] primeira linha\n    segunda linha\n    terceira [[Link]] #tag\n- [ ] simples @{2026-11-26}\n\n\n## Feito\n\n**Complete**\n- [x] pronto\n\n\n***\n\n## Archive\n\n- [x] velho\n- [x] antigo\n\n%% kanban:settings\n```\n{\"kanban-plugin\":\"board\",\"list-collapse\":[false,true]}\n```\n%%";

    #[test]
    fn parses_multiline_archive_and_settings() {
        let board = Board::parse(SYNTHETIC);
        assert_eq!(board.lanes.len(), 2);
        assert_eq!(
            board.lanes[0].cards[0].text,
            "primeira linha\nsegunda linha\nterceira [[Link]] #tag"
        );
        assert_eq!(board.lanes[0].cards[1].text, "simples @{2026-11-26}");
        let archive = board.archive.as_ref().unwrap();
        assert_eq!(archive.title, "Archive");
        assert_eq!(archive.cards.len(), 2);
        let settings = board.settings.as_ref().unwrap();
        assert!(settings.collapsed(1));
        assert!(!settings.collapsed(0));
        assert_eq!(board.serialize(), SYNTHETIC);
    }

    #[test]
    fn toggling_and_moving_cards() {
        let mut board = Board::parse(SYNTHETIC);
        board.lanes[0].cards[1].set_done(true);
        assert!(board.serialize().contains("- [x] simples @{2026-11-26}"));
        assert!(board.move_card((0, 0), 1, 0));
        assert!(board.lanes[1].cards[0].done());
        assert_eq!(board.lanes[0].cards.len(), 1);
        assert!(board.move_card((1, 0), 0, 1));
        assert!(!board.lanes[0].cards[1].done());
        assert!(board.move_card((0, 0), 0, 2));
        assert_eq!(board.lanes[0].cards[1].text, "simples @{2026-11-26}");
        let reparsed = Board::parse(&board.serialize());
        assert_eq!(reparsed.lanes, board.lanes);
    }

    #[test]
    fn lanes_archive_and_new_board() {
        let mut board = Board::parse(SYNTHETIC);
        board.archive_card(0, 1);
        assert_eq!(board.archive.as_ref().unwrap().cards.len(), 3);
        board.add_lane("Nova");
        assert!(board.serialize().contains("\"list-collapse\":[false,true,false]"));
        assert!(board.move_lane(2, 0));
        assert_eq!(board.lanes[0].title, "Nova");
        assert!(board.serialize().contains("\"list-collapse\":[false,false,true]"));
        board.remove_lane(0);
        assert!(board.serialize().contains("\"list-collapse\":[false,true]"));
        let fresh = Board::new_board(&[("A fazer", false), ("Fazendo", false), ("Feito", true)]);
        let text = fresh.serialize();
        assert!(has_kanban_frontmatter(&text));
        assert_eq!(Board::parse(&text), fresh);
        assert!(text.ends_with("```\n{\"kanban-plugin\":\"board\",\"list-collapse\":[false,false,false]}\n```\n%%"));
    }

    #[test]
    fn basic_list_cards_without_checkbox() {
        let text = "---\nkanban-plugin: basic\n---\n\n## L\n\n- sem caixa\n\n\n";
        let board = Board::parse(text);
        assert_eq!(board.lanes[0].cards[0].check, None);
        assert_eq!(board.serialize(), text);
    }
}
