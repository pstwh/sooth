use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};
use sooth_i18n::Language;

use crate::i18n::{t, tf};
use crate::services::connections::{self, toml_string};
use crate::services::terminal::which;
use crate::settings::{self, McpServer};

const READ_ONLY_TOOLS: [&str; 14] = [
    "vault_info",
    "search_notes",
    "read_note",
    "list_notes",
    "recent_activity",
    "related_notes",
    "list_tags",
    "notes_with_tag",
    "list_tasks",
    "list_recordings",
    "time_report",
    "work_context",
    "get_transcript",
    "list_bookmarks",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Running { agent: String },
    Ready { text: String, date: NaiveDate },
    Failed(String),
}

#[derive(Clone)]
pub struct Briefing {
    status: Arc<Mutex<Status>>,
    started: Arc<Mutex<Option<Instant>>>,
}

impl Default for Briefing {
    fn default() -> Self {
        Self {
            status: Arc::new(Mutex::new(Status::Idle)),
            started: Arc::new(Mutex::new(None)),
        }
    }
}

pub fn supported(agent: &str) -> bool {
    matches!(agent, "claude" | "codex") && connections::agent(agent).is_some_and(connections::agent_installed)
}

fn vault_key(vault_root: &Path) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    vault_root.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn cache_dir() -> PathBuf {
    settings::data_dir().join("assistant").join("briefings")
}

fn cache_path(vault_root: &Path, date: NaiveDate) -> PathBuf {
    cache_dir().join(format!("{}-{date}.md", vault_key(vault_root)))
}

pub fn history(vault_root: &Path, limit: usize) -> Vec<NaiveDate> {
    let prefix = vault_key(vault_root);
    let mut dates: Vec<NaiveDate> = std::fs::read_dir(cache_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let rest = name.strip_prefix(&format!("{prefix}-"))?.strip_suffix(".md")?;
            NaiveDate::parse_from_str(rest, "%Y-%m-%d").ok()
        })
        .collect();
    dates.sort_unstable_by(|a, b| b.cmp(a));
    dates.truncate(limit);
    dates
}

pub fn load(vault_root: &Path, date: NaiveDate) -> Option<(String, Option<chrono::DateTime<chrono::Local>>)> {
    let path = cache_path(vault_root, date);
    let text = std::fs::read_to_string(&path).ok()?;
    let time = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(Into::into);
    Some((text, time))
}

pub fn month_name(date: NaiveDate) -> &'static str {
    match date.month() {
        1 => t("briefing.month.january"),
        2 => t("briefing.month.february"),
        3 => t("briefing.month.march"),
        4 => t("briefing.month.april"),
        5 => t("briefing.month.may"),
        6 => t("briefing.month.june"),
        7 => t("briefing.month.july"),
        8 => t("briefing.month.august"),
        9 => t("briefing.month.september"),
        10 => t("briefing.month.october"),
        11 => t("briefing.month.november"),
        _ => t("briefing.month.december"),
    }
}

pub fn split_suggestions(text: &str) -> (String, Vec<String>) {
    let mut summary = Vec::new();
    let mut suggestions = Vec::new();
    let mut in_suggestions = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let heading = trimmed
            .trim_start_matches('#')
            .trim()
            .trim_end_matches(':')
            .to_lowercase();
        if trimmed.starts_with('#') && matches!(heading.as_str(), "sugestões" | "sugestoes" | "suggestions") {
            in_suggestions = true;
            continue;
        }
        if !in_suggestions {
            summary.push(line);
            continue;
        }
        let item = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| {
                let digits = trimmed.find(|c: char| !c.is_ascii_digit())?;
                (digits > 0).then(|| trimmed[digits..].trim_start_matches(['.', ')']).trim_start())
            });
        match item {
            Some(item) if !item.trim().is_empty() => suggestions.push(item.trim().to_string()),
            _ if !trimmed.is_empty() => {
                if let Some(last) = suggestions.last_mut() {
                    last.push(' ');
                    last.push_str(trimmed);
                }
            }
            _ => {}
        }
    }
    (summary.join("\n").trim().to_string(), suggestions)
}

pub fn weekday_name(date: NaiveDate) -> &'static str {
    match date.weekday() {
        chrono::Weekday::Mon => t("briefing.weekday.monday"),
        chrono::Weekday::Tue => t("briefing.weekday.tuesday"),
        chrono::Weekday::Wed => t("briefing.weekday.wednesday"),
        chrono::Weekday::Thu => t("briefing.weekday.thursday"),
        chrono::Weekday::Fri => t("briefing.weekday.friday"),
        chrono::Weekday::Sat => t("briefing.weekday.saturday"),
        chrono::Weekday::Sun => t("briefing.weekday.sunday"),
    }
}

fn reply_language() -> &'static str {
    match sooth_i18n::language() {
        Language::English => "English",
        Language::Portuguese => "Brazilian Portuguese",
    }
}

fn suggestions_heading() -> &'static str {
    match sooth_i18n::language() {
        Language::English => "Suggestions",
        Language::Portuguese => "Sugestões",
    }
}

pub fn prompt(date: NaiveDate, daily_today: &str, daily_yesterday: &str, servers: &[McpServer]) -> String {
    let others: Vec<String> = servers
        .iter()
        .filter(|s| s.name != connections::BUILTIN_NAME)
        .map(|s| {
            if s.description.trim().is_empty() {
                s.name.clone()
            } else {
                format!("{} ({})", s.name, s.description.trim())
            }
        })
        .collect();
    let mut text = format!(
        "Today is {}. Prepare the user's daily briefing, like Slack does when someone opens the app in the morning.\n\
Use the tools of the sooth MCP server, which gives access to their notes vault:\n\
- read today's daily note (\"{daily_today}\") and yesterday's (\"{daily_yesterday}\") with read_note, if they exist;\n\
- use list_tasks to find pending tasks, highlighting the ones due today, the overdue ones and the ones due in the next 2 days;\n\
- use recent_activity (3 days), list_recordings and time_report (from yesterday to today) to recall meetings, cards the user worked on and ongoing topics.\n",
        date.format("%A, %Y-%m-%d")
    );
    if !others.is_empty() {
        text.push_str(&format!(
            "Also check these other connected sources when they have calendar events, tasks or messages relevant to today: {}.\n",
            others.join(", ")
        ));
    }
    text.push_str(&format!(
        "Do not create, edit or delete anything: only read.\n\
Reply only with the final text, in {language}, in Markdown, in two parts:\n\
1. The summary: a short, friendly opening sentence followed by at most 6 objective bullet points \
(what is planned for today, deadlines, pending items, what was left over from yesterday). If nothing is planned, say so in one sentence.\n\
2. A line exactly equal to \"## {heading}\" followed by 3 to 5 bullet points with suggestions for the next few days: next steps for ongoing projects, \
things to prepare before deadlines and meetings, ideas or notes worth revisiting and connections between topics the user may not have noticed. \
Each suggestion must be a concrete action, in one sentence, starting with a verb.\n\
Cite notes as [[Note name]]. No other headings and no preamble.",
        language = reply_language(),
        heading = suggestions_heading(),
    ));
    text
}

fn run_with_timeout(mut command: Command, timeout: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or(t("briefing.no_output"))?;
    let mut stderr = child.stderr.take().ok_or(t("briefing.no_output"))?;
    let out = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let err = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t("briefing.timeout").into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !status.success() {
        let detail = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
        return Err(tf("briefing.agent_failed", &[("detail", &detail)]).trim().to_string());
    }
    Ok(stdout)
}

fn generate(agent: &str, vault_root: &Path, servers: &[McpServer], prompt: &str) -> Result<String, String> {
    let dir = settings::data_dir().join("assistant");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = match agent {
        "claude" => {
            let program = which("claude").ok_or(t("briefing.claude_missing"))?;
            let spec = connections::launch_spec("claude", "", vault_root, servers)?;
            let config = spec
                .args
                .iter()
                .skip_while(|a| *a != "--mcp-config")
                .nth(1)
                .cloned()
                .ok_or(t("briefing.mcp_config_missing"))?;
            let mut command = sooth_tools::process::command(program);
            command
                .current_dir(vault_root)
                .arg("-p")
                .arg(prompt)
                .args(["--output-format", "text", "--no-session-persistence", "--mcp-config"])
                .arg(config)
                .arg("--allowedTools");
            for tool in READ_ONLY_TOOLS {
                command.arg(format!("mcp__{}__{tool}", connections::BUILTIN_NAME));
            }
            for server in servers.iter().filter(|s| s.name != connections::BUILTIN_NAME) {
                command.arg(format!("mcp__{}", server.name));
            }
            run_with_timeout(command, Duration::from_secs(240))?
        }
        "codex" => {
            let program = which("codex").ok_or(t("briefing.codex_missing"))?;
            let output = dir.join("briefing-codex.txt");
            let _ = std::fs::remove_file(&output);
            let mut command = sooth_tools::process::command(program);
            command
                .current_dir(vault_root)
                .args(["exec", "--skip-git-repo-check", "--ephemeral", "--sandbox", "read-only"])
                .arg("-c")
                .arg(format!("approval_policy={}", toml_string("never")))
                .args(connections::codex_args(servers))
                .arg("-o")
                .arg(&output)
                .arg(prompt);
            run_with_timeout(command, Duration::from_secs(240))?;
            std::fs::read_to_string(&output).map_err(|e| e.to_string())?
        }
        _ => return Err(t("briefing.unsupported_agent").into()),
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(t("briefing.empty_reply").into());
    }
    Ok(text)
}

impl Briefing {
    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or(Status::Idle)
    }

    pub fn elapsed(&self) -> Option<Duration> {
        self.started.lock().ok().and_then(|s| s.map(|i| i.elapsed()))
    }

    pub fn load_cached(&self, vault_root: &Path, date: NaiveDate) -> bool {
        let Ok(text) = std::fs::read_to_string(cache_path(vault_root, date)) else {
            return false;
        };
        if let Ok(mut status) = self.status.lock() {
            *status = Status::Ready { text, date };
        }
        true
    }

    pub fn start(
        &self,
        agent: &str,
        vault_root: &Path,
        servers: Vec<McpServer>,
        prompt: String,
        date: NaiveDate,
        ctx: egui::Context,
    ) {
        if matches!(self.status(), Status::Running { .. }) {
            return;
        }
        if let Ok(mut status) = self.status.lock() {
            *status = Status::Running {
                agent: agent.to_string(),
            };
        }
        if let Ok(mut started) = self.started.lock() {
            *started = Some(Instant::now());
        }
        let status = self.status.clone();
        let agent = agent.to_string();
        let vault_root = vault_root.to_path_buf();
        std::thread::spawn(move || {
            let result = generate(&agent, &vault_root, &servers, &prompt);
            let next = match result {
                Ok(text) => {
                    let path = cache_path(&vault_root, date);
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path, &text);
                    Status::Ready { text, date }
                }
                Err(e) => Status::Failed(e),
            };
            if let Ok(mut status) = status.lock() {
                *status = next;
            }
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_mentions_daily_notes_and_sources() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        let servers = vec![McpServer {
            name: "agenda".into(),
            description: "calendário".into(),
            ..Default::default()
        }];
        let text = prompt(date, "Diário/2026-11-26.md", "Diário/2026-11-25.md", &servers);
        assert!(text.contains("Thursday, 2026-11-26"));
        assert!(text.contains("\"Diário/2026-11-26.md\""));
        assert!(text.contains("agenda (calendário)"));
        assert!(text.contains("only read"));
        assert!(text.contains(&format!("## {}", suggestions_heading())));
    }

    #[test]
    fn splits_summary_and_suggestions() {
        let text =
            "Oi!\n\n- tarefa A\n\n## Sugestões\n\n- Preparar a demo de [[X]]\n  antes de sexta\n2. Retomar a nota Y\n";
        let (summary, suggestions) = split_suggestions(text);
        assert_eq!(summary, "Oi!\n\n- tarefa A");
        assert_eq!(
            suggestions,
            vec![
                "Preparar a demo de [[X]] antes de sexta".to_string(),
                "Retomar a nota Y".to_string()
            ]
        );
        assert_eq!(split_suggestions("só resumo").1, Vec::<String>::new());
    }
}
