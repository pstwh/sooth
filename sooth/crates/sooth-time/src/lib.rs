use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

const ACTIVE_FILE: &str = "active.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Period {
    pub board: String,
    pub card: String,
    pub title: String,
    pub project: Option<String>,
    pub start: String,
    pub end: String,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Active {
    pub board: String,
    pub card: String,
    pub title: String,
    pub project: Option<String>,
    pub start: String,
}

fn parse(value: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|d| d.with_timezone(&Local))
}

impl Period {
    pub fn start(&self) -> Option<DateTime<Local>> {
        parse(&self.start)
    }

    pub fn end(&self) -> Option<DateTime<Local>> {
        parse(&self.end)
    }

    pub fn duration(&self) -> Duration {
        match (self.start(), self.end()) {
            (Some(start), Some(end)) if end > start => end - start,
            _ => Duration::zero(),
        }
    }

    pub fn key(&self) -> (String, String) {
        (self.board.clone(), self.card.clone())
    }

    pub fn within(&self, first: NaiveDate, last: NaiveDate) -> Duration {
        let (Some(start), Some(end)) = (self.start(), self.end()) else {
            return Duration::zero();
        };
        let (from, _) = day_bounds(first);
        let (_, until) = day_bounds(last);
        let a = start.max(from);
        let b = end.min(until);
        if b > a { b - a } else { Duration::zero() }
    }
}

impl Active {
    pub fn start(&self) -> Option<DateTime<Local>> {
        parse(&self.start)
    }

    pub fn elapsed(&self) -> Duration {
        self.start().map(|s| Local::now() - s).unwrap_or_else(Duration::zero)
    }

    pub fn into_period(self, end: DateTime<Local>) -> Period {
        Period {
            board: self.board,
            card: self.card,
            title: self.title,
            project: self.project,
            start: self.start,
            end: end.to_rfc3339(),
            source: None,
        }
    }
}

pub fn day_bounds(date: NaiveDate) -> (DateTime<Local>, DateTime<Local>) {
    let start = Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap_or_default())
        .earliest()
        .unwrap_or_else(Local::now);
    let next = date.succ_opt().unwrap_or(date);
    let end = Local
        .from_local_datetime(&next.and_hms_opt(0, 0, 0).unwrap_or_default())
        .earliest()
        .unwrap_or(start);
    (start, end)
}

pub fn machine() -> String {
    let raw = std::env::var("SOOTH_MACHINE")
        .ok()
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "local".into());
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() { "local".into() } else { cleaned }
}

pub fn dir(vault_root: &Path) -> PathBuf {
    vault_root.join(".sooth").join("time")
}

fn machine_dir(vault_root: &Path) -> PathBuf {
    dir(vault_root).join(machine())
}

fn month_file(vault_root: &Path, when: DateTime<Local>) -> PathBuf {
    machine_dir(vault_root).join(format!("{}.jsonl", when.format("%Y-%m")))
}

pub fn append(vault_root: &Path, period: &Period) -> std::io::Result<()> {
    let when = period.start().unwrap_or_else(Local::now);
    let path = month_file(vault_root, when);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{}", serde_json::to_string(period).unwrap_or_default())
}

pub fn append_many(vault_root: &Path, periods: &[Period]) -> std::io::Result<()> {
    let mut grouped: BTreeMap<PathBuf, Vec<&Period>> = BTreeMap::new();
    for period in periods {
        let when = period.start().unwrap_or_else(Local::now);
        grouped.entry(month_file(vault_root, when)).or_default().push(period);
    }
    for (path, items) in grouped {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        for item in items {
            writeln!(file, "{}", serde_json::to_string(item).unwrap_or_default())?;
        }
    }
    Ok(())
}

pub fn read_all(vault_root: &Path) -> Vec<Period> {
    let mut periods = Vec::new();
    let Ok(machines) = std::fs::read_dir(dir(vault_root)) else {
        return periods;
    };
    for machine in machines.flatten() {
        let Ok(files) = std::fs::read_dir(machine.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            periods.extend(text.lines().filter_map(|l| serde_json::from_str::<Period>(l).ok()));
        }
    }
    periods.sort_by(|a, b| a.start.cmp(&b.start));
    periods
}

pub fn read_range(vault_root: &Path, first: NaiveDate, last: NaiveDate) -> Vec<Period> {
    read_all(vault_root)
        .into_iter()
        .filter(|p| p.within(first, last) > Duration::zero())
        .collect()
}

pub fn active(vault_root: &Path) -> Option<Active> {
    let text = std::fs::read_to_string(machine_dir(vault_root).join(ACTIVE_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn start(
    vault_root: &Path,
    board: &str,
    card: &str,
    title: &str,
    project: Option<String>,
) -> std::io::Result<Option<Period>> {
    let finished = stop(vault_root)?;
    let active = Active {
        board: board.to_string(),
        card: card.to_string(),
        title: title.to_string(),
        project,
        start: Local::now().to_rfc3339(),
    };
    let dir = machine_dir(vault_root);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(ACTIVE_FILE),
        serde_json::to_string_pretty(&active).unwrap_or_default(),
    )?;
    Ok(finished)
}

pub fn stop(vault_root: &Path) -> std::io::Result<Option<Period>> {
    let Some(active) = active(vault_root) else {
        return Ok(None);
    };
    let path = machine_dir(vault_root).join(ACTIVE_FILE);
    let period = active.into_period(Local::now());
    if period.duration() >= Duration::seconds(30) {
        append(vault_root, &period)?;
    }
    std::fs::remove_file(path)?;
    Ok(Some(period))
}

pub fn totals_by_card(periods: &[Period]) -> BTreeMap<(String, String), Duration> {
    let mut totals = BTreeMap::new();
    for period in periods {
        *totals.entry(period.key()).or_insert_with(Duration::zero) += period.duration();
    }
    totals
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayItem {
    pub board: String,
    pub card: String,
    pub title: String,
    pub project: Option<String>,
    pub minutes: i64,
    pub first: Option<DateTime<Local>>,
    pub last: Option<DateTime<Local>>,
}

pub fn day_summary(periods: &[Period], date: NaiveDate) -> Vec<DayItem> {
    let mut items: Vec<DayItem> = Vec::new();
    let (from, until) = day_bounds(date);
    for period in periods {
        let spent = period.within(date, date);
        if spent <= Duration::zero() {
            continue;
        }
        let start = period.start().map(|s| s.max(from));
        let end = period.end().map(|e| e.min(until));
        match items
            .iter_mut()
            .find(|i| i.board == period.board && i.card == period.card)
        {
            Some(item) => {
                item.minutes += spent.num_seconds();
                item.first = item.first.min(start).or(start);
                item.last = item.last.max(end);
            }
            None => items.push(DayItem {
                board: period.board.clone(),
                card: period.card.clone(),
                title: period.title.clone(),
                project: period.project.clone(),
                minutes: spent.num_seconds(),
                first: start,
                last: end,
            }),
        }
    }
    for item in &mut items {
        item.minutes = (item.minutes + 30) / 60;
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.minutes));
    items
}

pub fn format_minutes(minutes: i64) -> String {
    if minutes >= 60 {
        format!("{}h{:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

pub fn new_card_id() -> String {
    let now = Local::now();
    let nanos = now.timestamp_subsec_nanos() as u64;
    let value = (now.timestamp() as u64).wrapping_mul(1_000_003) ^ nanos.wrapping_mul(2_654_435_761);
    let mut out = String::from("s");
    let mut rest = value;
    for _ in 0..6 {
        let digit = (rest % 36) as u32;
        out.push(std::char::from_digit(digit, 36).unwrap_or('0'));
        rest /= 36;
    }
    out
}

pub fn card_id(text: &str) -> Option<&str> {
    let first = text.lines().next().unwrap_or("").trim_end();
    let (_, id) = first.rsplit_once(" ^")?;
    let valid = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then_some(id)
}

pub fn strip_card_id(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let first = lines[0];
    let without = match card_id(first) {
        Some(id) => first.trim_end().strip_suffix(&format!(" ^{id}")).unwrap_or(first),
        None => first,
    };
    lines[0] = without;
    lines.join("\n")
}

pub fn with_card_id(text: &str, id: &str) -> String {
    if card_id(text).is_some() {
        return text.to_string();
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.is_empty() {
        return format!("^{id}");
    }
    lines[0] = format!("{} ^{id}", lines[0].trim_end());
    lines.join("\n")
}

pub fn card_title(text: &str) -> String {
    let first = strip_card_id(text);
    let line = first.lines().next().unwrap_or("").trim();
    line.split_whitespace()
        .filter(|w| !w.starts_with('#') && !w.starts_with("@{") && !w.starts_with("[["))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn card_tags(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|w| w.strip_prefix('#'))
        .map(|t| t.trim_end_matches([',', '.', ';']).to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32) -> String {
        Local.with_ymd_and_hms(2026, 11, 26, h, m, 0).unwrap().to_rfc3339()
    }

    #[test]
    fn card_ids_round_trip() {
        let id = new_card_id();
        assert!(id.starts_with('s') && id.len() == 7);
        let text = with_card_id("Pipeline #dados\nnotas", &id);
        assert_eq!(card_id(&text), Some(id.as_str()));
        assert_eq!(strip_card_id(&text), "Pipeline #dados\nnotas");
        assert_eq!(with_card_id(&text, "outro"), text);
        assert_eq!(card_title(&text), "Pipeline");
        assert_eq!(card_tags(&text), vec!["dados"]);
        assert_eq!(card_id("e-mail ^ nada"), None);
    }

    #[test]
    fn summarizes_a_day_and_clips_ranges() {
        let periods = vec![
            Period {
                board: "B.md".into(),
                card: "a".into(),
                title: "A".into(),
                start: at(9, 0),
                end: at(10, 30),
                ..Default::default()
            },
            Period {
                board: "B.md".into(),
                card: "a".into(),
                title: "A".into(),
                start: at(14, 0),
                end: at(14, 30),
                ..Default::default()
            },
            Period {
                board: "B.md".into(),
                card: "b".into(),
                title: "B".into(),
                start: at(11, 0),
                end: at(11, 45),
                ..Default::default()
            },
        ];
        let day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        let summary = day_summary(&periods, day);
        assert_eq!(summary[0].title, "A");
        assert_eq!(summary[0].minutes, 120);
        assert_eq!(summary[1].minutes, 45);
        assert_eq!(format_minutes(summary[0].minutes), "2h00");
        let other = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        assert!(day_summary(&periods, other).is_empty());
        assert_eq!(
            totals_by_card(&periods)[&("B.md".into(), "a".into())],
            Duration::minutes(120)
        );
    }

    #[test]
    fn logs_per_machine_and_tracks_active() {
        let root = std::env::temp_dir().join(format!("sooth-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let period = Period {
            board: "B.md".into(),
            card: "a".into(),
            title: "A".into(),
            start: at(9, 0),
            end: at(10, 0),
            ..Default::default()
        };
        append(&root, &period).unwrap();
        append_many(&root, std::slice::from_ref(&period)).unwrap();
        assert_eq!(read_all(&root).len(), 2);
        let day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        assert_eq!(read_range(&root, day, day).len(), 2);
        assert!(active(&root).is_none());
        start(&root, "B.md", "b", "B", None).unwrap();
        assert_eq!(active(&root).unwrap().card, "b");
        let stopped = stop(&root).unwrap().unwrap();
        assert_eq!(stopped.card, "b");
        assert!(active(&root).is_none());
        assert_eq!(read_all(&root).len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
