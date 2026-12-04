use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::i18n::{t, tf};

mod i18n;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const LOGIN_REQUIRED: &str = "login";

#[derive(Clone, Debug, Default)]
pub struct Spec {
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub url: String,
    pub headers: Vec<(String, String)>,
}

pub struct Client {
    transport: Transport,
    next_id: i64,
    pub instructions: String,
    pub server_name: String,
}

enum Transport {
    Stdio(Pipe),
    Http(Http),
}

struct Pipe {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
}

struct Http {
    agent: ureq::Agent,
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn tool_prefix(name: &str) -> String {
    let key: String = name
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let key = key.trim_matches('_').to_string();
    if key.is_empty() { "server".into() } else { key }
}

pub fn is_server_exited(err: &str) -> bool {
    sooth_i18n::Language::ALL.into_iter().any(|language| {
        crate::i18n::catalog()
            .lookup(language, "mcp.server_exited")
            .is_some_and(|text| err.starts_with(text))
    })
}

fn error_message(response: &Value) -> Option<String> {
    let error = response.get("error")?;
    Some(
        error
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string()),
    )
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

impl Pipe {
    fn start(spec: &Spec) -> Result<Self, String> {
        let program = sooth_tools::process::find_program(&spec.command)
            .map(|path| path.into_os_string())
            .unwrap_or_else(|| spec.command.clone().into());
        let mut child = sooth_tools::process::command(program)
            .args(&spec.args)
            .envs(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| tf("mcp.start_failed", &[("command", &spec.command), ("error", &e)]))?;
        let stdout = child.stdout.take().ok_or("child process has no stdout")?;
        let stdin = child.stdin.take().ok_or("child process has no stdin")?;
        let (tx, messages) = channel::<Value>();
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
        Ok(Self { child, stdin, messages })
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{message}").map_err(|e| tf("mcp.server_exited_error", &[("error", &e)]))?;
        self.stdin
            .flush()
            .map_err(|e| tf("mcp.server_exited_error", &[("error", &e)]))
    }

    fn answer_server_request(&mut self, message: &Value) {
        let Some(id) = message.get("id").cloned() else {
            return;
        };
        let reply = if message.get("method").and_then(Value::as_str) == Some("ping") {
            json!({"jsonrpc": "2.0", "id": id, "result": {}})
        } else {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported by sooth"}})
        };
        let _ = self.send(&reply);
    }

    fn request(&mut self, message: &Value, id: i64, timeout: Duration) -> Result<Value, String> {
        self.send(message)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let value = self.messages.recv_timeout(left).map_err(|_| {
                if left.is_zero() {
                    t("mcp.server_timeout").to_string()
                } else {
                    t("mcp.server_exited").to_string()
                }
            })?;
            if value.get("method").is_some() {
                self.answer_server_request(&value);
                continue;
            }
            if value.get("id").and_then(Value::as_i64) == Some(id) {
                return Ok(value);
            }
        }
    }
}

impl Http {
    fn post(&mut self, body: &Value, id: Option<i64>, timeout: Duration) -> Result<Option<Value>, String> {
        let mut request = self
            .agent
            .post(&self.url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL_VERSION);
        for (key, value) in &self.headers {
            request = request.header(key.as_str(), value.as_str());
        }
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session.as_str());
        }
        let mut response = request.send(body.to_string()).map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err(LOGIN_REQUIRED.into());
        }
        if status >= 400 {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            return Err(format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()));
        }
        if let Some(value) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            self.session = Some(value.to_string());
        }
        let Some(id) = id else {
            return Ok(None);
        };
        let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
        parse_http_body(&text, id)
            .map(Some)
            .ok_or_else(|| t("mcp.invalid_response").to_string())
    }
}

impl Client {
    pub fn connect(spec: &Spec, timeout: Duration) -> Result<Self, String> {
        let transport = match spec.transport.as_str() {
            "http" => {
                if spec.url.trim().is_empty() {
                    return Err(t("mcp.empty_url").into());
                }
                Transport::Http(Http {
                    agent: ureq::Agent::config_builder().http_status_as_error(false).build().into(),
                    url: spec.url.clone(),
                    headers: spec.headers.clone(),
                    session: None,
                })
            }
            "sse" => return Err(t("mcp.sse_unsupported").into()),
            _ => {
                if spec.command.trim().is_empty() {
                    return Err(t("mcp.empty_command").into());
                }
                Transport::Stdio(Pipe::start(spec)?)
            }
        };
        let mut client = Self {
            transport,
            next_id: 0,
            instructions: String::new(),
            server_name: String::new(),
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "sooth", "version": env!("CARGO_PKG_VERSION")}
            }),
            timeout,
        )?;
        client.instructions = init
            .get("instructions")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        client.server_name = init
            .pointer("/serverInfo/name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        client.notify("notifications/initialized", timeout)?;
        Ok(client)
    }

    fn notify(&mut self, method: &str, timeout: Duration) -> Result<(), String> {
        let message = json!({"jsonrpc": "2.0", "method": method});
        match &mut self.transport {
            Transport::Stdio(stdio) => stdio.send(&message),
            Transport::Http(http) => http.post(&message, None, timeout).map(|_| ()),
        }
    }

    pub fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let response = match &mut self.transport {
            Transport::Stdio(stdio) => stdio.request(&message, id, timeout)?,
            Transport::Http(http) => http.post(&message, Some(id), timeout)?.ok_or(t("mcp.empty_response"))?,
        };
        if let Some(message) = error_message(&response) {
            return Err(message);
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    pub fn list_tools(&mut self, timeout: Duration) -> Result<Vec<Value>, String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let result = self.request("tools/list", params, timeout)?;
            if let Some(list) = result.get("tools").and_then(Value::as_array) {
                tools.extend(list.iter().cloned());
            }
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    pub fn call_tool(&mut self, name: &str, arguments: &Value, timeout: Duration) -> Result<Value, String> {
        self.request("tools/call", json!({"name": name, "arguments": arguments}), timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_SERVER: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","method":"ping","id":"s1"}\n{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","serverInfo":{"name":"fake"},"instructions":"be nice","capabilities":{}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"pong"}]}}\n' "$id" ;;
  esac
done
"#;

    #[test]
    fn talks_to_a_stdio_server() {
        let spec = Spec {
            transport: "stdio".into(),
            command: "sh".into(),
            args: vec!["-c".into(), FAKE_SERVER.into()],
            ..Default::default()
        };
        let timeout = Duration::from_secs(10);
        let mut client = Client::connect(&spec, timeout).unwrap();
        assert_eq!(client.instructions, "be nice");
        assert_eq!(client.server_name, "fake");
        let tools = client.list_tools(timeout).unwrap();
        assert_eq!(tools[0]["name"], "echo");
        let result = client.call_tool("echo", &json!({}), timeout).unwrap();
        assert_eq!(result["content"][0]["text"], "pong");
    }

    #[test]
    fn parses_sse_bodies() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let value = parse_http_body(body, 2).unwrap();
        assert_eq!(value["result"]["tools"][0]["name"], "a");
    }

    #[test]
    fn prefixes_are_valid_tool_names() {
        assert_eq!(tool_prefix("github"), "github");
        assert_eq!(tool_prefix(" Meu GitLab! "), "Meu_GitLab");
        assert_eq!(tool_prefix("***"), "server");
    }

    #[test]
    fn reports_a_missing_command() {
        let spec = Spec {
            command: "/nonexistent/mcp".into(),
            ..Default::default()
        };
        assert!(Client::connect(&spec, Duration::from_secs(1)).is_err());
    }
}
