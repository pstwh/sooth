use std::collections::HashSet;

use chrono::{DateTime, Local};

use crate::app::App;
use crate::i18n::{t, tf, tn};
use crate::services::legacy_import::{KbCard, KbData, SOURCE_PREFIX, import_key};

const BOARD_STEM: &str = "Aplicação legada";
const SETTINGS: &str = "%% kanban:settings\n```\n{\"kanban-plugin\":\"board\"}\n```\n%%";
const IMPORT_LANE: &str = "Importados da aplicação legada";

fn is_done_lane(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    [
        "feito",
        "done",
        "concluído",
        "concluido",
        "finalizado",
        "pronto",
        "entregue",
        "complete",
        "completed",
        "finished",
    ]
    .iter()
    .any(|w| lower == *w)
}

fn tag_of(text: &str) -> String {
    let slug: String = text
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '/' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    slug.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

pub fn card_id_for(card: &KbCard) -> String {
    format!("kb{}", card.id)
}

fn card_markdown(card: &KbCard, done: bool) -> String {
    let mut first = card.title.replace('\n', " ").trim().to_string();
    for tag in &card.tags {
        let tag = tag_of(tag);
        if !tag.is_empty() {
            first.push_str(&format!(" #{tag}"));
        }
    }
    if let Some(project) = &card.project {
        let tag = tag_of(project);
        if !tag.is_empty() && tag.chars().count() <= 30 && !card.tags.iter().any(|t| tag_of(t) == tag) {
            first.push_str(&format!(" #{tag}"));
        }
    }
    first.push_str(&format!(" ^{}", card_id_for(card)));
    let mut lines = vec![format!("- [{}] {first}", if done { 'x' } else { ' ' })];
    for line in card
        .description
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
    {
        lines.push(format!("    {line}"));
    }
    lines.join("\n")
}

pub fn board_text(data: &KbData) -> String {
    let mut out = String::from("---\n\nkanban-plugin: board\n\n---\n\n");
    let mut columns = data.columns.clone();
    for card in &data.cards {
        if !card.archived && !card.column.is_empty() && !columns.contains(&card.column) {
            columns.push(card.column.clone());
        }
    }
    for column in &columns {
        let done = is_done_lane(column);
        out.push_str(&format!("## {column}\n\n"));
        if done {
            out.push_str("**Complete**\n");
        }
        for card in data.cards.iter().filter(|c| !c.archived && &c.column == column) {
            out.push_str(&card_markdown(card, done));
            out.push('\n');
        }
        out.push_str("\n\n\n");
    }
    let archived: Vec<&KbCard> = data.cards.iter().filter(|c| c.archived).collect();
    if !archived.is_empty() {
        out.push_str("***\n\n## Archive\n\n");
        for card in archived {
            out.push_str(&card_markdown(card, true));
            out.push('\n');
        }
    }
    out.push_str("\n\n");
    out.push_str(SETTINGS);
    out
}

fn existing_ids(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|line| sooth_time::card_id(line.trim_start().trim_start_matches("- ")))
        .map(str::to_string)
        .collect()
}

pub fn merge_into(existing: &str, data: &KbData) -> (String, usize) {
    let known = existing_ids(existing);
    let missing: Vec<&KbCard> = data
        .cards
        .iter()
        .filter(|c| !c.archived && !known.contains(&card_id_for(c)))
        .collect();
    if missing.is_empty() {
        return (existing.to_string(), 0);
    }
    let mut lane = format!("## {IMPORT_LANE}\n\n");
    for card in &missing {
        lane.push_str(&card_markdown(card, false));
        lane.push('\n');
    }
    lane.push_str("\n\n\n");
    let insert_at = ["\n***\n", "\n%% kanban:settings"]
        .iter()
        .filter_map(|marker| existing.find(marker).map(|p| p + 1))
        .min()
        .unwrap_or(existing.len());
    let mut out = existing.to_string();
    out.insert_str(insert_at, &lane);
    (out, missing.len())
}

fn parse_time(value: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|d| d.with_timezone(&Local))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
                .ok()
                .and_then(|n| n.and_local_timezone(Local).single())
        })
}

pub fn periods_for(data: &KbData, board: &str) -> Vec<sooth_time::Period> {
    let mut periods = Vec::new();
    for card in &data.cards {
        for (started, ended) in &card.periods {
            let (Some(start), Some(end)) = (parse_time(started), ended.as_deref().and_then(parse_time)) else {
                continue;
            };
            if end <= start {
                continue;
            }
            periods.push(sooth_time::Period {
                board: board.to_string(),
                card: card_id_for(card),
                title: card.title.clone(),
                project: card.project.clone(),
                start: start.to_rfc3339(),
                end: end.to_rfc3339(),
                source: Some(format!("{SOURCE_PREFIX}{}:{started}", card.id)),
            });
        }
    }
    periods
}

pub fn import_legacy(app: &mut App, data: &KbData) -> Result<Option<String>, String> {
    let vault = app.vault.as_mut().ok_or(t("kanban_board.no_vault"))?;
    if data.cards.is_empty() {
        return Ok(None);
    }
    let folder = vault.new_note_folder(None);
    let board = sooth_vault::join(&folder, &format!("{BOARD_STEM}.md"));
    let (text, added) = match vault.read_text(&board) {
        Ok(existing) => merge_into(&existing, data),
        Err(_) => (board_text(data), data.cards.iter().filter(|c| !c.archived).count()),
    };
    if added > 0 || !vault.files.contains_key(&board) {
        vault.write_text(&board, &text).map_err(|e| e.to_string())?;
    }
    let known: HashSet<String> = sooth_time::read_all(&vault.root)
        .into_iter()
        .filter_map(|p| p.source)
        .map(|source| import_key(&source).to_string())
        .collect();
    let periods: Vec<sooth_time::Period> = periods_for(data, &board)
        .into_iter()
        .filter(|p| p.source.as_deref().is_none_or(|s| !known.contains(import_key(s))))
        .collect();
    let minutes: i64 = periods.iter().map(|p| p.duration().num_minutes()).sum();
    sooth_time::append_many(&vault.root, &periods).map_err(|e| e.to_string())?;
    if added == 0 && periods.is_empty() {
        return Ok(Some(t("kanban_board.already_imported").into()));
    }
    let cards = tn("kanban_board.cards", added as u64, &[]);
    let board_name = sooth_vault::stem_of(&board);
    if periods.is_empty() {
        return Ok(Some(tf(
            "kanban_board.imported",
            &[("cards", &cards), ("board", &board_name)],
        )));
    }
    let history = tn(
        "kanban_board.work_periods",
        periods.len() as u64,
        &[("duration", &sooth_time::format_minutes(minutes))],
    );
    Ok(Some(tf(
        "kanban_board.imported_with_history",
        &[("cards", &cards), ("board", &board_name), ("periods", &history)],
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> KbData {
        KbData {
            columns: vec!["A fazer".into(), "Feito".into()],
            cards: vec![
                KbCard {
                    id: 3,
                    title: "Pipeline de dados".into(),
                    description: "linha 1\n\nlinha 2".into(),
                    column: "A fazer".into(),
                    project: Some("Projeto Alfa".into()),
                    tags: vec!["dados".into()],
                    periods: vec![("2026-11-26T12:00:00Z".into(), Some("2026-11-26T13:30:00Z".into()))],
                    ..Default::default()
                },
                KbCard {
                    id: 4,
                    title: "Entregue".into(),
                    column: "Feito".into(),
                    ..Default::default()
                },
                KbCard {
                    id: 5,
                    title: "Velho".into(),
                    archived: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn writes_obsidian_kanban_board() {
        let text = board_text(&data());
        assert!(text.starts_with("---\n\nkanban-plugin: board\n\n---\n\n## A fazer\n\n"));
        assert!(text.contains("- [ ] Pipeline de dados #dados #projeto-alfa ^kb3\n    linha 1\n    linha 2\n"));
        assert!(text.contains("## Feito\n\n**Complete**\n- [x] Entregue ^kb4\n"));
        assert!(text.contains("***\n\n## Archive\n\n- [x] Velho ^kb5\n"));
        assert!(text.ends_with("%%"));
        let periods = periods_for(&data(), "Aplicação legada.md");
        assert_eq!(periods.len(), 1);
        assert_eq!(periods[0].card, "kb3");
        assert_eq!(periods[0].duration().num_minutes(), 90);
    }

    #[test]
    fn merges_only_missing_cards() {
        let full = board_text(&data());
        let (same, added) = merge_into(&full, &data());
        assert_eq!(added, 0);
        assert_eq!(same, full);
        let partial = "---\n\nkanban-plugin: board\n\n---\n\n## A fazer\n\n- [ ] Outro ^kb4\n\n\n\n%% kanban:settings\n```\n{}\n```\n%%";
        let (merged, added) = merge_into(partial, &data());
        assert_eq!(added, 1);
        assert!(merged.contains("## Importados da aplicação legada\n\n- [ ] Pipeline de dados"));
        assert!(merged.find("Importados").unwrap() < merged.find("%% kanban:settings").unwrap());
    }
}
