use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};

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
    [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ][date.month0() as usize]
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
        if trimmed.starts_with('#') && (heading == "sugestões" || heading == "sugestoes") {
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
        chrono::Weekday::Mon => "segunda-feira",
        chrono::Weekday::Tue => "terça-feira",
        chrono::Weekday::Wed => "quarta-feira",
        chrono::Weekday::Thu => "quinta-feira",
        chrono::Weekday::Fri => "sexta-feira",
        chrono::Weekday::Sat => "sábado",
        chrono::Weekday::Sun => "domingo",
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
        "Hoje é {}, {}. Prepare o resumo do dia do usuário, como o Slack faz quando a pessoa abre o app de manhã.\n\
Use as ferramentas do servidor MCP sooth, que dá acesso ao cofre de notas dele:\n\
- leia a nota diária de hoje (\"{daily_today}\") e a de ontem (\"{daily_yesterday}\") com read_note, se existirem;\n\
- use list_tasks para achar tarefas pendentes, destacando as que vencem hoje, as atrasadas e as dos próximos 2 dias;\n\
- use recent_activity (3 dias), list_recordings e time_report (de ontem até hoje) para lembrar reuniões, cards em que o usuário trabalhou e assuntos em andamento.\n",
        weekday_name(date),
        date.format("%d/%m/%Y")
    );
    if !others.is_empty() {
        text.push_str(&format!(
            "Consulte também estas outras fontes conectadas quando tiverem agenda, tarefas ou mensagens relevantes para hoje: {}.\n",
            others.join(", ")
        ));
    }
    text.push_str(
        "Não crie, não edite e não apague nada: só leia.\n\
Responda apenas com o texto final, em português, em Markdown, em duas partes:\n\
1. O resumo: uma frase de abertura curta e amigável e depois no máximo 6 tópicos objetivos \
(o que está previsto para hoje, prazos, pendências, o que ficou de ontem). Se não houver nada previsto, diga isso em uma frase.\n\
2. Uma linha exatamente igual a \"## Sugestões\" seguida de 3 a 5 tópicos com sugestões para os próximos dias: próximos passos de projetos em andamento, \
coisas para preparar antes de prazos e reuniões, ideias ou notas que merecem ser retomadas e conexões entre assuntos que o usuário talvez não tenha percebido. \
Cada sugestão deve ser uma ação concreta, em uma frase, começando por um verbo.\n\
Cite notas como [[Nome da nota]]. Sem outros títulos e sem preâmbulo.",
    );
    text
}

fn run_with_timeout(mut command: Command, timeout: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("sem saída")?;
    let mut stderr = child.stderr.take().ok_or("sem saída")?;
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
            return Err("o assistente demorou demais para responder".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !status.success() {
        let detail = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
        return Err(format!("o assistente encerrou com erro {detail}").trim().to_string());
    }
    Ok(stdout)
}

fn generate(agent: &str, vault_root: &Path, servers: &[McpServer], prompt: &str) -> Result<String, String> {
    let dir = settings::data_dir().join("assistant");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = match agent {
        "claude" => {
            let program = which("claude").ok_or("o Claude Code não está instalado")?;
            let spec = connections::launch_spec("claude", "", vault_root, servers)?;
            let config = spec
                .args
                .iter()
                .skip_while(|a| *a != "--mcp-config")
                .nth(1)
                .cloned()
                .ok_or("configuração MCP ausente")?;
            let mut command = Command::new(program);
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
            let program = which("codex").ok_or("o Codex não está instalado")?;
            let output = dir.join("briefing-codex.txt");
            let _ = std::fs::remove_file(&output);
            let mut command = Command::new(program);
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
        _ => return Err("o resumo do dia funciona com o Claude Code ou o Codex".into()),
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("o assistente não devolveu nenhum texto".into());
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
        assert!(text.contains("quinta-feira, 26/11/2026"));
        assert!(text.contains("\"Diário/2026-11-26.md\""));
        assert!(text.contains("agenda (calendário)"));
        assert!(text.contains("só leia"));
        assert!(text.contains("## Sugestões"));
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
