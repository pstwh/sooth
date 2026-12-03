use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use mcp_client::{Client, Spec};
use serde_json::{Value, json};
use sooth_tools::host::{self, PluginTools};

pub const NO_GATEWAY_ENV: &str = "SOOTH_MCP_NO_GATEWAY";
const SEPARATOR: &str = "__";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(600);
const INFO_WAIT: Duration = Duration::from_secs(8);
const TOOLS_WAIT: Duration = Duration::from_secs(20);
const REMOTE_INSTRUCTIONS_LIMIT: usize = 2000;

struct Connected {
    client: Client,
    tools: Vec<Value>,
}

enum State {
    Connecting,
    Ready(Connected),
    Failed(String),
}

pub struct Remote {
    pub name: String,
    pub prefix: String,
    pub description: String,
    spec: Spec,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
pub struct Extensions {
    pub plugins: Vec<PluginTools>,
    pub plugin_errors: Vec<(PathBuf, String)>,
    pub remotes: Vec<Arc<Remote>>,
    pub skipped: Vec<(String, String)>,
    started: Option<Instant>,
}

fn pairs(value: Option<&Value>) -> Vec<(String, String)> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|pair| {
                    let pair = pair.as_array()?;
                    Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str()?.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn is_sooth_mcp(command: &str) -> bool {
    Path::new(command)
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy() == "sooth-mcp")
}

impl Remote {
    fn new(name: String, description: String, spec: Spec) -> Self {
        Self {
            prefix: mcp_client::tool_prefix(&name),
            name,
            description,
            spec,
            state: Mutex::new(State::Connecting),
            changed: Condvar::new(),
        }
    }

    fn connect(&self) -> Result<Connected, String> {
        let mut client = Client::connect(&self.spec, CONNECT_TIMEOUT)?;
        let tools = client.list_tools(LIST_TIMEOUT)?;
        Ok(Connected { client, tools })
    }

    fn start(self: &Arc<Self>) {
        let remote = self.clone();
        std::thread::spawn(move || {
            let state = match remote.connect() {
                Ok(connected) => State::Ready(connected),
                Err(err) if err == mcp_client::LOGIN_REQUIRED => {
                    State::Failed("login required: connect to it directly in the assistant".into())
                }
                Err(err) => State::Failed(err),
            };
            *remote.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
            remote.changed.notify_all();
        });
    }

    fn wait_until(&self, deadline: Instant) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*state, State::Connecting) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .map(|(guard, _)| guard)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    pub fn status(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            State::Connecting => json!({"status": "connecting"}),
            State::Ready(connected) => json!({"status": "ready", "tools": connected.tools.len()}),
            State::Failed(err) => json!({"status": "failed", "error": err}),
        }
    }

    fn instructions(&self) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            State::Ready(connected) => Some(connected.client.instructions.clone()),
            _ => None,
        }
    }

    fn tools(&self) -> Vec<Value> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let State::Ready(connected) = &*state else {
            return Vec::new();
        };
        connected
            .tools
            .iter()
            .filter_map(|tool| {
                let name = tool.get("name")?.as_str()?;
                let mut exposed = tool.clone();
                exposed["name"] = json!(format!("{}{SEPARATOR}{name}", self.prefix));
                let description = tool.get("description").and_then(Value::as_str).unwrap_or_default();
                exposed["description"] = json!(format!("[{}] {description}", self.name));
                Some(exposed)
            })
            .collect()
    }

    fn call(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let State::Ready(connected) = &mut *state {
            match connected.client.call_tool(name, arguments, CALL_TIMEOUT) {
                Err(err) if mcp_client::is_server_exited(&err) => {}
                result => return result,
            }
        }
        let mut connected = self.connect()?;
        let result = connected.client.call_tool(name, arguments, CALL_TIMEOUT);
        *state = State::Ready(connected);
        result
    }
}

impl Extensions {
    pub fn load(config: &Value) -> Self {
        let disabled = strings(config.get("disabled_plugins"));
        let dirs = host::search_dirs(&strings(config.get("plugin_dirs")));
        Self::build(config, host::discover(&dirs, &disabled))
    }

    fn build(config: &Value, discovery: host::Discovery) -> Self {
        let mut extensions = Self {
            plugins: discovery.plugins,
            plugin_errors: discovery.errors,
            started: Some(Instant::now()),
            ..Default::default()
        };
        if std::env::var_os(NO_GATEWAY_ENV).is_some() {
            return extensions;
        }
        let servers = config
            .get("mcp_servers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for server in servers {
            let text = |key: &str| server.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let flag = |key: &str| server.get(key).and_then(Value::as_bool).unwrap_or(false);
            let name = text("name");
            if name.trim().is_empty() || !flag("enabled") || !flag("expose") || name == "sooth" {
                continue;
            }
            let mut spec = Spec {
                transport: text("transport"),
                command: text("command"),
                args: strings(server.get("args")),
                env: pairs(server.get("env")),
                url: text("url"),
                headers: pairs(server.get("headers")),
            };
            if spec.transport == "sse" {
                extensions
                    .skipped
                    .push((name, "SSE connections are not routed through sooth".into()));
                continue;
            }
            if spec.transport != "http" && is_sooth_mcp(&spec.command) {
                continue;
            }
            spec.env.push((NO_GATEWAY_ENV.into(), "1".into()));
            let remote = Remote::new(name, text("description"), spec);
            if extensions.remotes.iter().any(|r| r.prefix == remote.prefix) {
                extensions
                    .skipped
                    .push((remote.name.clone(), format!("duplicate prefix {}", remote.prefix)));
                continue;
            }
            extensions.remotes.push(Arc::new(remote));
        }
        for remote in &extensions.remotes {
            remote.start();
        }
        extensions
    }

    fn wait(&self, limit: Duration) {
        let deadline = self.started.unwrap_or_else(Instant::now) + limit;
        for remote in &self.remotes {
            remote.wait_until(deadline);
        }
    }

    pub fn tools(&self, core: &[Value]) -> Vec<Value> {
        let mut names: Vec<String> = core
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let mut all = Vec::new();
        for plugin in &self.plugins {
            for tool in &plugin.tools {
                let Some(name) = tool.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if names.iter().any(|n| n == name) {
                    continue;
                }
                names.push(name.to_string());
                all.push(tool.clone());
            }
        }
        self.wait(TOOLS_WAIT);
        for remote in &self.remotes {
            all.extend(remote.tools());
        }
        all
    }

    pub fn instructions(&self) -> String {
        let mut out = String::new();
        for plugin in &self.plugins {
            if !plugin.instructions.trim().is_empty() {
                out.push_str("\n\n");
                out.push_str(plugin.instructions.trim());
            }
        }
        if self.remotes.is_empty() {
            return out;
        }
        self.wait(INFO_WAIT);
        out.push_str(
            "\n\nThis server is also a gateway to other MCP servers the user connected in sooth. Their tools are \
             named <server>__<tool> and behave exactly as on the original server:",
        );
        for remote in &self.remotes {
            out.push_str(&format!("\n- {}__*: {}", remote.prefix, remote.name));
            if !remote.description.trim().is_empty() {
                out.push_str(&format!(" ({})", remote.description.trim()));
            }
            if let Some(instructions) = remote.instructions().filter(|i| !i.trim().is_empty()) {
                let short: String = instructions.trim().chars().take(REMOTE_INSTRUCTIONS_LIMIT).collect();
                out.push_str(&format!(". Its instructions: {short}"));
            }
        }
        out
    }

    pub fn plugin_for(&self, name: &str) -> Option<&PluginTools> {
        self.plugins.iter().find(|p| p.has_tool(name))
    }

    pub fn remote_for<'a>(&self, name: &'a str) -> Option<(&Arc<Remote>, &'a str)> {
        let (prefix, tool) = name.split_once(SEPARATOR)?;
        let remote = self.remotes.iter().find(|r| r.prefix == prefix)?;
        Some((remote, tool))
    }

    pub fn call_remote(remote: &Remote, tool: &str, arguments: &Value) -> Result<Value, String> {
        remote.call(tool, arguments)
    }

    pub fn status(&self) -> Value {
        json!({
            "plugins": self.plugins.iter().map(|p| json!({
                "id": p.id,
                "tools": p.tools.iter().filter_map(|t| t.get("name").cloned()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "plugin_errors": self.plugin_errors.iter().map(|(path, err)| json!({
                "path": path,
                "error": err,
            })).collect::<Vec<_>>(),
            "connections": self.remotes.iter().map(|r| {
                let mut status = r.status();
                status["name"] = json!(r.name);
                status["prefix"] = json!(r.prefix);
                status
            }).chain(self.skipped.iter().map(|(name, reason)| json!({
                "name": name,
                "status": "skipped",
                "error": reason,
            }))).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_exposed_servers() {
        let config = json!({
            "mcp_servers": [
                {"name": "a", "enabled": true, "expose": true, "command": "/nonexistent/a", "env": [["K", "V"]]},
                {"name": "b", "enabled": true, "expose": false, "command": "x"},
                {"name": "c", "enabled": false, "expose": true, "command": "x"},
                {"name": "d", "enabled": true, "expose": true, "transport": "sse", "url": "http://x"},
                {"name": "e", "enabled": true, "expose": true, "command": "/usr/bin/sooth-mcp"}
            ]
        });
        let extensions = Extensions::build(&config, host::Discovery::default());
        let names: Vec<&str> = extensions.remotes.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a"]);
        assert_eq!(extensions.remotes[0].spec.env[0], ("K".into(), "V".into()));
        assert_eq!(extensions.skipped[0].0, "d");
        extensions.wait(Duration::from_secs(5));
        assert_eq!(extensions.remotes[0].status()["status"], "failed");
        assert!(
            extensions
                .tools(&[])
                .iter()
                .all(|t| !t["name"].as_str().unwrap().starts_with("a__"))
        );
    }
}
