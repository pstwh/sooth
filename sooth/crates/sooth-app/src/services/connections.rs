use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::i18n::t;
use crate::services::terminal::{LaunchSpec, which};
use crate::settings::{self, McpServer};

pub const BUILTIN_NAME: &str = "sooth";

pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub program: &'static str,
    pub install: &'static str,
}

impl Agent {
    pub fn label(&self) -> &'static str {
        if self.id == "custom" {
            t("connections.agent_custom_name")
        } else {
            self.name
        }
    }

    pub fn description(&self) -> &'static str {
        match self.id {
            "claude" => t("connections.agent_claude_description"),
            "codex" => t("connections.agent_codex_description"),
            _ => t("connections.agent_custom_description"),
        }
    }
}

pub const AGENTS: [Agent; 3] = [
    Agent {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        install: "npm install -g @anthropic-ai/claude-code",
    },
    Agent {
        id: "codex",
        name: "Codex",
        program: "codex",
        install: "npm install -g @openai/codex",
    },
    Agent {
        id: "custom",
        name: "",
        program: "",
        install: "",
    },
];

pub fn agent(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id == id)
}

pub fn agent_installed(agent: &Agent) -> bool {
    agent.program.is_empty() || which(agent.program).is_some()
}

pub fn builtin(vault_root: &Path) -> McpServer {
    McpServer {
        name: BUILTIN_NAME.into(),
        enabled: true,
        transport: "stdio".into(),
        command: crate::services::mcp_http::binary_path().to_string_lossy().to_string(),
        args: vec!["--vault".into(), vault_root.to_string_lossy().to_string()],
        env: vec![("SOOTH_MCP_PROPOSE".into(), "1".into())],
        description: t("connections.builtin_description").into(),
        ..Default::default()
    }
}

pub fn active_servers(vault_root: &Path, servers: &[McpServer]) -> Vec<McpServer> {
    let mut all = vec![builtin(vault_root)];
    all.extend(
        servers
            .iter()
            .filter(|s| s.enabled && !s.expose && !s.name.trim().is_empty() && s.name != BUILTIN_NAME)
            .cloned(),
    );
    all
}

pub fn exposed(servers: &[McpServer]) -> impl Iterator<Item = &McpServer> {
    servers
        .iter()
        .filter(|s| s.enabled && s.expose && s.transport != "sse" && s.name != BUILTIN_NAME)
}

fn pairs_object(pairs: &[(String, String)]) -> Value {
    Value::Object(
        pairs
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), Value::String(v.clone())))
            .collect(),
    )
}

pub fn claude_config(servers: &[McpServer]) -> Value {
    let mut map = serde_json::Map::new();
    for server in servers {
        let entry = match server.transport.as_str() {
            "http" | "sse" => json!({
                "type": server.transport,
                "url": server.url,
                "headers": pairs_object(&server.headers),
            }),
            _ => json!({
                "type": "stdio",
                "command": server.command,
                "args": server.args,
                "env": pairs_object(&server.env),
            }),
        };
        map.insert(server.name.clone(), entry);
    }
    json!({ "mcpServers": map })
}

pub fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_table(pairs: &[(String, String)]) -> String {
    let items: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .map(|(k, v)| format!("{}={}", toml_string(k.trim()), toml_string(v)))
        .collect();
    format!("{{{}}}", items.join(","))
}

pub fn config_key(name: &str) -> String {
    let key: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if key.is_empty() { "server".into() } else { key }
}

pub fn codex_args(servers: &[McpServer]) -> Vec<String> {
    let mut args = Vec::new();
    let mut push = |key: &str, field: &str, value: String| {
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{key}.{field}={value}"));
    };
    for server in servers {
        let key = config_key(&server.name);
        match server.transport.as_str() {
            "sse" => continue,
            "http" => {
                push(&key, "url", toml_string(&server.url));
                if !server.headers.is_empty() {
                    push(&key, "http_headers", toml_table(&server.headers));
                }
            }
            _ => {
                push(&key, "command", toml_string(&server.command));
                let list: Vec<String> = server.args.iter().map(|a| toml_string(a)).collect();
                push(&key, "args", format!("[{}]", list.join(",")));
                if !server.env.is_empty() {
                    push(&key, "env", toml_table(&server.env));
                }
            }
        }
    }
    args
}

pub fn system_prompt(vault_root: &Path, servers: &[McpServer]) -> String {
    let vault = vault_root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let others: Vec<String> = servers
        .iter()
        .filter(|s| s.name != BUILTIN_NAME)
        .map(|s| {
            if s.description.trim().is_empty() {
                s.name.clone()
            } else {
                format!("{} ({})", s.name, s.description.trim())
            }
        })
        .collect();
    let mut prompt = format!(
        "You are running inside sooth, the user's second brain. The current directory is the notes vault \"{vault}\" (Obsidian format: markdown, [[wikilinks]], frontmatter, .excalidraw.md drawings). \
The \"sooth\" MCP server gives access to notes, search, audio recordings and their transcripts, tasks, tags and bookmarks: prefer its tools to search and read what the user has already written down before answering, and to create or edit notes and Excalidraw drawings (read_drawing and edit_drawing). \
Every edit made through it becomes a suggestion that the user previews and approves or rejects in sooth: tell the user the suggestion is waiting for approval and do not try to write the same files by other means. \
When citing a note, use the [[Note name]] format. Reply in the user's language."
    );
    if !others.is_empty() {
        prompt.push_str(&format!(
            " Other sources connected by the user, also available as MCP servers: {}. Use them when the question involves those sources.",
            others.join(", ")
        ));
    }
    prompt
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn claude_user_servers() -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let path = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(|dir| PathBuf::from(dir).join(".claude.json"))
        .unwrap_or_else(|| home.join(".claude.json"));
    read_external(&path).into_iter().map(|s| s.name).collect()
}

pub fn launch_spec(
    agent_id: &str,
    custom: &str,
    vault_root: &Path,
    servers: &[McpServer],
) -> Result<LaunchSpec, String> {
    let config_path = settings::data_dir().join("assistant").join("mcp.json");
    let config = if agent_id == "claude" {
        let known = claude_user_servers();
        let missing: Vec<McpServer> = servers
            .iter()
            .filter(|s| s.name == BUILTIN_NAME || !known.contains(&s.name))
            .cloned()
            .collect();
        claude_config(&missing)
    } else {
        claude_config(servers)
    };
    write_private(&config_path, &serde_json::to_string_pretty(&config).unwrap_or_default())?;
    let prompt = system_prompt(vault_root, servers);
    let mut env = vec![
        ("SOOTH_VAULT".to_string(), vault_root.to_string_lossy().to_string()),
        (
            "SOOTH_MCP_CONFIG".to_string(),
            config_path.to_string_lossy().to_string(),
        ),
    ];
    let (program, args) = match agent_id {
        "claude" => {
            let program = which("claude").ok_or(t("connections.claude_not_installed"))?;
            (
                program.to_string_lossy().to_string(),
                vec![
                    "--mcp-config".to_string(),
                    config_path.to_string_lossy().to_string(),
                    "--append-system-prompt".to_string(),
                    prompt,
                ],
            )
        }
        "codex" => {
            let program = which("codex").ok_or(t("connections.codex_not_installed"))?;
            let mut args = codex_args(servers);
            args.push("-c".into());
            args.push(format!("developer_instructions={}", toml_string(&prompt)));
            (program.to_string_lossy().to_string(), args)
        }
        _ => {
            if custom.trim().is_empty() {
                return Err(t("connections.command_required").into());
            }
            env.push(("SOOTH_SYSTEM_PROMPT".to_string(), prompt));
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            (shell, vec!["-lc".to_string(), custom.trim().to_string()])
        }
    };
    Ok(LaunchSpec {
        program,
        args,
        env,
        cwd: vault_root.to_path_buf(),
    })
}

pub fn split_command_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                has_token = true;
            }
            (None, '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    has_token = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if has_token || !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            (None, c) => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token || !current.is_empty() {
        out.push(current);
    }
    out
}

pub fn join_command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .filter(|part| !part.is_empty())
        .map(|part| {
            if part.is_empty() || part.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
                format!("\"{}\"", part.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_pairs(text: &str, separator: char) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(separator)?;
            let key = key.trim();
            (!key.is_empty()).then(|| (key.to_string(), value.trim().to_string()))
        })
        .collect()
}

pub fn format_pairs(pairs: &[(String, String)], separator: &str) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}{separator}{v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn server_from_json(name: &str, value: &Value) -> Option<McpServer> {
    let pairs = |key: &str| -> Vec<(String, String)> {
        value
            .get(key)
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let kind = value.get("type").and_then(Value::as_str).unwrap_or_default();
    if let Some(url) = value.get("url").and_then(Value::as_str) {
        return Some(McpServer {
            name: name.to_string(),
            enabled: true,
            transport: if kind == "sse" { "sse".into() } else { "http".into() },
            url: url.to_string(),
            headers: pairs("headers"),
            ..Default::default()
        });
    }
    let command = value.get("command").and_then(Value::as_str)?;
    Some(McpServer {
        name: name.to_string(),
        enabled: true,
        transport: "stdio".into(),
        command: command.to_string(),
        args: value
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        env: pairs("env"),
        ..Default::default()
    })
}

pub fn import_sources() -> Vec<(String, PathBuf)> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        ("Claude Code".into(), home.join(".claude.json")),
        (
            "Claude Desktop".into(),
            config.join("Claude").join("claude_desktop_config.json"),
        ),
        ("Cursor".into(), home.join(".cursor").join("mcp.json")),
    ]
}

pub fn read_external(path: &Path) -> Vec<McpServer> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("mcpServers")
        .and_then(Value::as_object)
        .map(|servers| {
            servers
                .iter()
                .filter(|(name, _)| name.as_str() != BUILTIN_NAME)
                .filter_map(|(name, v)| server_from_json(name, v))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub enum Probe {
    Running,
    Ready(Vec<String>),
    NeedsLogin,
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Probes {
    inner: Arc<Mutex<HashMap<String, Probe>>>,
}

impl Probes {
    pub fn get(&self, name: &str) -> Option<Probe> {
        self.inner.lock().ok().and_then(|m| m.get(name).cloned())
    }

    pub fn start(&self, server: McpServer, ctx: egui::Context) {
        if matches!(self.get(&server.name), Some(Probe::Running)) {
            return;
        }
        if let Ok(mut map) = self.inner.lock() {
            map.insert(server.name.clone(), Probe::Running);
        }
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let result = match server.transport.as_str() {
                "sse" => Err(t("connections.sse_tested_by_assistant").to_string()),
                _ => probe(&server),
            };
            let probe = match result {
                Ok(tools) => Probe::Ready(tools),
                Err(e) if e == mcp_client::LOGIN_REQUIRED => Probe::NeedsLogin,
                Err(e) => Probe::Failed(e),
            };
            if let Ok(mut map) = inner.lock() {
                map.insert(server.name.clone(), probe);
            }
            ctx.request_repaint();
        });
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

pub fn spec(server: &McpServer) -> mcp_client::Spec {
    let command = which(&server.command)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| server.command.clone());
    mcp_client::Spec {
        transport: server.transport.clone(),
        command,
        args: server.args.clone(),
        env: server.env.clone(),
        url: server.url.clone(),
        headers: server.headers.clone(),
    }
}

fn probe(server: &McpServer) -> Result<Vec<String>, String> {
    let mut client = mcp_client::Client::connect(&spec(server), PROBE_TIMEOUT)?;
    Ok(client
        .list_tools(PROBE_TIMEOUT)?
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
        .collect())
}

pub struct Preset {
    pub name: &'static str,
    pub icon: &'static str,
    pub transport: &'static str,
    pub url: &'static str,
    pub command: &'static str,
    pub header: Option<(&'static str, &'static str)>,
}

impl Preset {
    pub fn title(&self) -> &'static str {
        match self.name {
            "notion" => "Notion",
            "linear" => "Linear",
            "github" => "GitHub",
            "context7" => "Context7",
            "arquivos" => t("connections.preset_files_title"),
            _ => t("connections.preset_web_title"),
        }
    }

    pub fn description(&self) -> &'static str {
        match self.name {
            "notion" => t("connections.preset_notion_description"),
            "linear" => t("connections.preset_linear_description"),
            "github" => t("connections.preset_github_description"),
            "context7" => t("connections.preset_context7_description"),
            "arquivos" => t("connections.preset_files_description"),
            _ => t("connections.preset_web_description"),
        }
    }
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        name: "notion",
        icon: sooth_api::icons::NOTEBOOK,
        transport: "http",
        url: "https://mcp.notion.com/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "linear",
        icon: sooth_api::icons::KANBAN,
        transport: "http",
        url: "https://mcp.linear.app/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "github",
        icon: sooth_api::icons::GIT_BRANCH,
        transport: "http",
        url: "https://api.githubcopilot.com/mcp/",
        command: "",
        header: Some(("Authorization", "Bearer ")),
    },
    Preset {
        name: "context7",
        icon: sooth_api::icons::BOOK_OPEN,
        transport: "http",
        url: "https://mcp.context7.com/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "arquivos",
        icon: sooth_api::icons::FOLDER_OPEN,
        transport: "stdio",
        url: "",
        command: "npx -y @modelcontextprotocol/server-filesystem ~/Documentos",
        header: None,
    },
    Preset {
        name: "web",
        icon: sooth_api::icons::GLOBE,
        transport: "stdio",
        url: "",
        command: "uvx mcp-server-fetch",
        header: None,
    },
];

pub fn from_preset(preset: &Preset) -> McpServer {
    let mut parts = split_command_line(preset.command);
    let home = std::env::var("HOME").unwrap_or_default();
    for part in &mut parts {
        if let Some(rest) = part.strip_prefix("~/") {
            *part = format!("{home}/{rest}");
        }
    }
    let command = if parts.is_empty() {
        String::new()
    } else {
        parts.remove(0)
    };
    McpServer {
        name: preset.name.into(),
        enabled: true,
        transport: preset.transport.into(),
        command,
        args: parts,
        url: preset.url.into(),
        headers: preset
            .header
            .map(|(k, v)| vec![(k.to_string(), v.to_string())])
            .unwrap_or_default(),
        description: preset.description().into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio(name: &str) -> McpServer {
        McpServer {
            name: name.into(),
            enabled: true,
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "pkg \"x\"".into()],
            env: vec![("TOKEN".into(), "a\"b".into())],
            ..Default::default()
        }
    }

    #[test]
    fn splits_and_joins_command_lines() {
        let parts = split_command_line(r#"npx -y "@scope/pkg" 'a b' c\ d """#);
        assert_eq!(parts, vec!["npx", "-y", "@scope/pkg", "a b", "c d", ""]);
        let joined = join_command_line("npx", &["a b".to_string(), "c".to_string()]);
        assert_eq!(split_command_line(&joined), vec!["npx", "a b", "c"]);
    }

    #[test]
    fn builds_codex_overrides() {
        let mut http = McpServer {
            name: "my server".into(),
            enabled: true,
            transport: "http".into(),
            url: "https://x/mcp".into(),
            headers: vec![("Authorization".into(), "Bearer t".into())],
            ..Default::default()
        };
        let args = codex_args(&[stdio("files"), http.clone()]);
        assert!(args.contains(&"mcp_servers.files.command=\"npx\"".to_string()));
        assert!(args.contains(&"mcp_servers.files.args=[\"-y\",\"pkg \\\"x\\\"\"]".to_string()));
        assert!(args.contains(&"mcp_servers.files.env={\"TOKEN\"=\"a\\\"b\"}".to_string()));
        assert!(args.contains(&"mcp_servers.my_server.url=\"https://x/mcp\"".to_string()));
        assert!(args.contains(&"mcp_servers.my_server.http_headers={\"Authorization\"=\"Bearer t\"}".to_string()));
        http.transport = "sse".into();
        assert!(codex_args(&[http]).is_empty());
    }

    #[test]
    fn builds_claude_config_and_reads_it_back() {
        let config = claude_config(&[stdio("files")]);
        assert_eq!(config["mcpServers"]["files"]["command"], "npx");
        assert_eq!(config["mcpServers"]["files"]["env"]["TOKEN"], "a\"b");
        let dir = std::env::temp_dir().join(format!("sooth-mcp-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.json");
        std::fs::write(&path, config.to_string()).unwrap();
        let back = read_external(&path);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].args, stdio("files").args);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
