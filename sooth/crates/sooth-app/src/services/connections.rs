use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::services::terminal::{LaunchSpec, which};
use crate::settings::{self, McpServer};

pub const BUILTIN_NAME: &str = "sooth";

pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub program: &'static str,
    pub description: &'static str,
    pub install: &'static str,
}

pub const AGENTS: [Agent; 3] = [
    Agent {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        description: "O assistente da Anthropic. Lê e escreve no seu cofre e usa todas as conexões.",
        install: "npm install -g @anthropic-ai/claude-code",
    },
    Agent {
        id: "codex",
        name: "Codex",
        program: "codex",
        description: "O assistente da OpenAI, com as mesmas conexões e o mesmo acesso ao cofre.",
        install: "npm install -g @openai/codex",
    },
    Agent {
        id: "custom",
        name: "Outro comando",
        program: "",
        description: "Qualquer outro assistente de terminal, como Gemini ou OpenCode.",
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
        description: "Suas notas, gravações, transcrições, tarefas e favoritos".into(),
        ..Default::default()
    }
}

pub fn active_servers(vault_root: &Path, servers: &[McpServer]) -> Vec<McpServer> {
    let mut all = vec![builtin(vault_root)];
    all.extend(
        servers
            .iter()
            .filter(|s| s.enabled && !s.name.trim().is_empty() && s.name != BUILTIN_NAME)
            .cloned(),
    );
    all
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
        "Você está rodando dentro do sooth, o segundo cérebro do usuário. O diretório atual é o cofre de notas \"{vault}\" (formato Obsidian: markdown, [[wikilinks]], frontmatter, desenhos .excalidraw.md). \
O servidor MCP \"sooth\" dá acesso às notas, à busca, às gravações de áudio e suas transcrições, às tarefas, às tags e aos favoritos: prefira as ferramentas dele para buscar e ler o que o usuário já registrou antes de responder, e para criar ou editar notas e desenhos Excalidraw (read_drawing e edit_drawing). \
Toda edição feita por ele vira uma sugestão que o usuário vê em prévia no sooth e aprova ou reprova: avise o usuário que a sugestão está esperando aprovação e não tente gravar os mesmos arquivos por outros meios. \
Ao citar uma nota, use o formato [[Nome da nota]]. Responda no idioma do usuário."
    );
    if !others.is_empty() {
        prompt.push_str(&format!(
            " Outras fontes conectadas pelo usuário, também disponíveis como servidores MCP: {}. Use-as quando a pergunta envolver essas fontes.",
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
            let program = which("claude").ok_or("o Claude Code não está instalado")?;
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
            let program = which("codex").ok_or("o Codex não está instalado")?;
            let mut args = codex_args(servers);
            args.push("-c".into());
            args.push(format!("developer_instructions={}", toml_string(&prompt)));
            (program.to_string_lossy().to_string(), args)
        }
        _ => {
            if custom.trim().is_empty() {
                return Err("informe o comando a executar".into());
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
                "http" => probe_http(&server),
                "sse" => Err("conexões SSE são testadas pelo próprio assistente".to_string()),
                _ => probe_stdio(&server),
            };
            let probe = match result {
                Ok(tools) => Probe::Ready(tools),
                Err(e) if e == "login" => Probe::NeedsLogin,
                Err(e) => Probe::Failed(e),
            };
            if let Ok(mut map) = inner.lock() {
                map.insert(server.name.clone(), probe);
            }
            ctx.request_repaint();
        });
    }
}

fn initialize_request() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "sooth", "version": env!("CARGO_PKG_VERSION") }
        }
    })
}

fn tool_names(response: &Value) -> Result<Vec<String>, String> {
    if let Some(error) = response.get("error") {
        return Err(error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("erro desconhecido")
            .to_string());
    }
    Ok(response
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

fn probe_stdio(server: &McpServer) -> Result<Vec<String>, String> {
    let program = which(&server.command).unwrap_or_else(|| PathBuf::from(&server.command));
    let mut child = Command::new(program)
        .args(&server.args)
        .envs(server.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("não foi possível iniciar \"{}\": {e}", server.command))?;
    let stdout = child.stdout.take().ok_or("sem saída")?;
    let mut stdin = child.stdin.take().ok_or("sem entrada")?;
    let (tx, rx) = channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else {
                break;
            };
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && tx.send(value).is_err()
            {
                break;
            }
        }
    });
    let mut send = |value: Value| -> Result<(), String> {
        writeln!(stdin, "{value}").map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())
    };
    let wait_for = |id: i64| -> Result<Value, String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let value = rx
                .recv_timeout(left)
                .map_err(|_| "o servidor não respondeu".to_string())?;
            if value.get("id").and_then(Value::as_i64) == Some(id) {
                return Ok(value);
            }
        }
    };
    let result = (|| {
        send(initialize_request())?;
        let init = wait_for(1)?;
        if let Some(error) = init.get("error") {
            return Err(error.to_string());
        }
        send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))?;
        tool_names(&wait_for(2)?)
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn parse_http_body(body: &str, id: i64) -> Option<Value> {
    let trimmed = body.trim_start();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).ok();
    }
    body.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .find(|v| v.get("id").and_then(Value::as_i64) == Some(id))
}

fn probe_http(server: &McpServer) -> Result<Vec<String>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut session: Option<String> = None;
    let mut post = |body: Value, id: Option<i64>| -> Result<Option<Value>, String> {
        let mut request = agent
            .post(&server.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18");
        for (key, value) in &server.headers {
            request = request.header(key.as_str(), value.as_str());
        }
        if let Some(session) = &session {
            request = request.header("Mcp-Session-Id", session.as_str());
        }
        let mut response = request.send(body.to_string()).map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err("login".into());
        }
        if status >= 400 {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            return Err(format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()));
        }
        if let Some(value) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            session = Some(value.to_string());
        }
        let Some(id) = id else {
            return Ok(None);
        };
        let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
        parse_http_body(&text, id)
            .map(Some)
            .ok_or_else(|| "resposta inválida do servidor".to_string())
    };
    post(initialize_request(), Some(1))?;
    let _ = post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), None);
    let tools = post(
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        Some(2),
    )?
    .ok_or("resposta vazia")?;
    tool_names(&tools)
}

pub struct Preset {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub transport: &'static str,
    pub url: &'static str,
    pub command: &'static str,
    pub header: Option<(&'static str, &'static str)>,
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        name: "notion",
        title: "Notion",
        description: "Páginas e bancos de dados do Notion",
        icon: sooth_api::icons::NOTEBOOK,
        transport: "http",
        url: "https://mcp.notion.com/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "linear",
        title: "Linear",
        description: "Issues e projetos do Linear",
        icon: sooth_api::icons::KANBAN,
        transport: "http",
        url: "https://mcp.linear.app/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "github",
        title: "GitHub",
        description: "Repositórios, issues e pull requests",
        icon: sooth_api::icons::GIT_BRANCH,
        transport: "http",
        url: "https://api.githubcopilot.com/mcp/",
        command: "",
        header: Some(("Authorization", "Bearer ")),
    },
    Preset {
        name: "context7",
        title: "Context7",
        description: "Documentação atualizada de bibliotecas",
        icon: sooth_api::icons::BOOK_OPEN,
        transport: "http",
        url: "https://mcp.context7.com/mcp",
        command: "",
        header: None,
    },
    Preset {
        name: "arquivos",
        title: "Arquivos",
        description: "Pastas do computador além do cofre",
        icon: sooth_api::icons::FOLDER_OPEN,
        transport: "stdio",
        url: "",
        command: "npx -y @modelcontextprotocol/server-filesystem ~/Documentos",
        header: None,
    },
    Preset {
        name: "web",
        title: "Web",
        description: "Ler páginas da internet",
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
        description: preset.description.into(),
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

    #[test]
    fn parses_sse_bodies() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let value = parse_http_body(body, 2).unwrap();
        assert_eq!(tool_names(&value).unwrap(), vec!["a"]);
    }
}
