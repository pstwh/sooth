use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::i18n::{t, tf};
use crate::services::connections::{self, toml_string};
use crate::services::terminal::which;
use crate::settings::McpServer;

#[derive(Clone, Debug, PartialEq)]
pub enum ChatEvent {
    Delta(String),
    Message(String),
    Tool(String),
    Session(String),
    Failed(String),
    Done,
}

#[derive(Clone, Debug, Default)]
pub struct ChatTurn {
    pub user: bool,
    pub text: String,
    pub tools: Vec<String>,
    pub images: Vec<PathBuf>,
}

struct Running {
    child: Arc<Mutex<Option<Child>>>,
    rx: Receiver<ChatEvent>,
    streamed: bool,
}

#[derive(Default)]
pub struct SideChat {
    pub turns: Vec<ChatTurn>,
    pub session: Option<String>,
    pub agent: String,
    pub input: String,
    pub attachments: Vec<PathBuf>,
    pub error: Option<String>,
    running: Option<Running>,
}

pub fn images_dir() -> PathBuf {
    crate::settings::cache_dir().join("chat-images")
}

fn with_images(message: &str, images: &[PathBuf]) -> String {
    if images.is_empty() {
        return message.to_string();
    }
    let list: Vec<String> = images.iter().map(|p| format!("- {}", p.display())).collect();
    let message = if message.trim().is_empty() {
        t("side_chat.see_attached_image")
    } else {
        message
    };
    format!(
        "{message}\n\nImages pasted by the user in this message (open each one with the Read tool before answering):\n{}",
        list.join("\n")
    )
}

pub fn tool_label(name: &str) -> String {
    let short = name.rsplit("__").next().unwrap_or(name);
    match short {
        "read_drawing" => t("side_chat.tool_read_drawing").into(),
        "edit_drawing" => t("side_chat.tool_edit_drawing").into(),
        "read_note" => t("side_chat.tool_read_note").into(),
        "search_notes" => t("side_chat.tool_search_notes").into(),
        "list_notes" | "Glob" => t("side_chat.tool_find_files").into(),
        "edit_note" | "append_to_note" | "create_note" | "set_properties" => t("side_chat.tool_edit_note").into(),
        "recent_activity" => t("side_chat.tool_recent_activity").into(),
        "related_notes" => t("side_chat.tool_related_notes").into(),
        "list_tasks" => t("side_chat.tool_list_tasks").into(),
        "get_transcript" | "list_recordings" | "recording_screens" => t("side_chat.tool_recordings").into(),
        "time_report" => t("side_chat.tool_time_report").into(),
        "work_context" => t("side_chat.tool_work_context").into(),
        "Read" => t("side_chat.tool_read_file").into(),
        "Grep" => t("side_chat.tool_grep").into(),
        other => tf("side_chat.tool_other", &[("tool", &other)]),
    }
}

pub fn parse_claude(line: &str) -> Vec<ChatEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    if let Some(id) = value.get("session_id").and_then(Value::as_str)
        && matches!(value.get("type").and_then(Value::as_str), Some("system" | "result"))
    {
        events.push(ChatEvent::Session(id.to_string()));
    }
    match value.get("type").and_then(Value::as_str) {
        Some("stream_event") => {
            let event = value.get("event").unwrap_or(&Value::Null);
            if event.get("type").and_then(Value::as_str) == Some("content_block_delta")
                && let Some(text) = event.pointer("/delta/text").and_then(Value::as_str)
            {
                events.push(ChatEvent::Delta(text.to_string()));
            }
            if event.get("type").and_then(Value::as_str) == Some("message_start") {
                events.push(ChatEvent::Message(String::new()));
            }
        }
        Some("assistant") => {
            for block in value
                .pointer("/message/content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            events.push(ChatEvent::Message(text.to_string()));
                        }
                    }
                    Some("tool_use") => {
                        if let Some(name) = block.get("name").and_then(Value::as_str) {
                            events.push(ChatEvent::Tool(tool_label(name)));
                        }
                    }
                    _ => {}
                }
            }
        }
        Some("result") if value.get("is_error").and_then(Value::as_bool) == Some(true) => {
            let message = value
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or(t("side_chat.exited_with_error"));
            events.push(ChatEvent::Failed(message.to_string()));
        }
        _ => {}
    }
    events
}

pub fn parse_codex(line: &str) -> Vec<ChatEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for key in ["thread_id", "session_id", "conversation_id"] {
        if let Some(id) = value.get(key).and_then(Value::as_str) {
            events.push(ChatEvent::Session(id.to_string()));
            break;
        }
    }
    let kind = value.get("type").and_then(Value::as_str).unwrap_or_default();
    let item = value.get("item").or_else(|| value.get("msg")).unwrap_or(&Value::Null);
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
    match (kind, item_type) {
        ("item.completed", "agent_message" | "assistant_message") | (_, "agent_message") => {
            if let Some(text) = item.get("text").or_else(|| item.get("message")).and_then(Value::as_str) {
                events.push(ChatEvent::Message(text.to_string()));
            }
        }
        ("item.started", "mcp_tool_call" | "command_execution" | "file_change") => {
            let name = item
                .get("tool")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(item_type);
            events.push(ChatEvent::Tool(tool_label(name)));
        }
        ("error" | "turn.failed", _) => {
            let message = value
                .get("message")
                .or_else(|| value.pointer("/error/message"))
                .and_then(Value::as_str)
                .unwrap_or(t("side_chat.exited_with_error"));
            events.push(ChatEvent::Failed(message.to_string()));
        }
        _ => {}
    }
    events
}

fn context_prompt(base: String, active: Option<&str>) -> String {
    let mut prompt = base;
    prompt
        .push_str(" You are in sooth's side panel: answer briefly and directly, in a few paragraphs or bullet points.");
    if let Some(path) = active {
        prompt.push_str(&format!(
            " The user has the file \"{path}\" open right now. When they say this, here, this note or this drawing, they mean that file. For Excalidraw drawings use read_drawing and edit_drawing; for notes use read_note and the note editing tools."
        ));
    }
    prompt
}

impl SideChat {
    pub fn attach_image(&mut self, image: &egui::ColorImage) -> Result<(), String> {
        let dir = images_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        let buffer = image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, rgba)
            .ok_or(t("side_chat.invalid_image"))?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut path = dir.join(format!("{stamp}.png"));
        let mut counter = 2;
        while path.exists() {
            path = dir.join(format!("{stamp}-{counter}.png"));
            counter += 1;
        }
        buffer
            .save_with_format(&path, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        self.attachments.push(path);
        Ok(())
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn reset(&mut self) {
        self.stop();
        self.turns.clear();
        self.session = None;
        self.error = None;
    }

    pub fn stop(&mut self) {
        if let Some(running) = self.running.take()
            && let Ok(mut child) = running.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
        }
    }

    pub fn send(
        &mut self,
        message: &str,
        agent: &str,
        vault_root: &Path,
        servers: &[McpServer],
        active: Option<&str>,
        ctx: egui::Context,
    ) {
        if self.running.is_some() || (message.trim().is_empty() && self.attachments.is_empty()) {
            return;
        }
        let images = std::mem::take(&mut self.attachments);
        if self.agent != agent {
            self.session = None;
            self.agent = agent.to_string();
        }
        self.error = None;
        self.turns.push(ChatTurn {
            user: true,
            text: message.trim().to_string(),
            tools: Vec::new(),
            images: images.clone(),
        });
        self.turns.push(ChatTurn::default());
        let command = match self.command(message.trim(), &images, agent, vault_root, servers, active) {
            Ok(command) => command,
            Err(e) => {
                self.error = Some(e);
                self.turns.pop();
                return;
            }
        };
        let (tx, rx) = channel();
        let child = Arc::new(Mutex::new(None));
        spawn(command, agent.to_string(), tx, child.clone(), ctx);
        self.running = Some(Running {
            child,
            rx,
            streamed: false,
        });
    }

    fn command(
        &self,
        message: &str,
        images: &[PathBuf],
        agent: &str,
        vault_root: &Path,
        servers: &[McpServer],
        active: Option<&str>,
    ) -> Result<Command, String> {
        let spec = connections::launch_spec(agent, "", vault_root, servers)?;
        let base = connections::system_prompt(vault_root, servers);
        let prompt = context_prompt(base, active);
        let mut command = match agent {
            "claude" => {
                let config = spec
                    .args
                    .iter()
                    .skip_while(|a| *a != "--mcp-config")
                    .nth(1)
                    .cloned()
                    .ok_or(t("side_chat.mcp_config_missing"))?;
                let mut command =
                    sooth_tools::process::command(which("claude").ok_or(t("side_chat.claude_not_installed"))?);
                command
                    .arg("-p")
                    .arg(with_images(message, images))
                    .args([
                        "--output-format",
                        "stream-json",
                        "--verbose",
                        "--include-partial-messages",
                    ])
                    .arg("--mcp-config")
                    .arg(config)
                    .arg("--append-system-prompt")
                    .arg(prompt)
                    .arg("--allowedTools")
                    .args(["Read", "Glob", "Grep"]);
                for server in servers {
                    command.arg(format!("mcp__{}", server.name));
                }
                command
                    .arg("--disallowedTools")
                    .args(["Edit", "Write", "MultiEdit", "NotebookEdit", "Bash"]);
                if !images.is_empty() {
                    command.arg("--add-dir").arg(images_dir());
                }
                if let Some(session) = &self.session {
                    command.arg("--resume").arg(session);
                }
                command
            }
            "codex" => {
                let mut command =
                    sooth_tools::process::command(which("codex").ok_or(t("side_chat.codex_not_installed"))?);
                command
                    .arg("exec")
                    .args(["--json", "--skip-git-repo-check", "--sandbox", "read-only"])
                    .arg("-c")
                    .arg(format!("approval_policy={}", toml_string("never")))
                    .args(connections::codex_args(servers))
                    .arg("-c")
                    .arg(format!("developer_instructions={}", toml_string(&prompt)));
                for image in images {
                    command.arg("--image").arg(image);
                }
                if let Some(session) = &self.session {
                    command.arg("resume").arg(session);
                }
                let text = if message.trim().is_empty() {
                    t("side_chat.see_attached_image")
                } else {
                    message
                };
                command.arg(text);
                command
            }
            _ => return Err(t("side_chat.unsupported_agent").into()),
        };
        command.current_dir(vault_root);
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        Ok(command)
    }

    pub fn poll(&mut self) {
        let Some(running) = self.running.as_mut() else {
            return;
        };
        let mut finished = false;
        while let Ok(event) = running.rx.try_recv() {
            let turn = self.turns.last_mut();
            match event {
                ChatEvent::Session(id) => self.session = Some(id),
                ChatEvent::Delta(text) => {
                    running.streamed = true;
                    if let Some(turn) = turn {
                        turn.text.push_str(&text);
                    }
                }
                ChatEvent::Message(text) => {
                    if text.is_empty() {
                        if let Some(turn) = turn
                            && !turn.text.is_empty()
                            && !turn.text.ends_with("\n\n")
                        {
                            turn.text.push_str("\n\n");
                        }
                        running.streamed = false;
                    } else if !running.streamed
                        && let Some(turn) = turn
                    {
                        if !turn.text.is_empty() {
                            turn.text.push_str("\n\n");
                        }
                        turn.text.push_str(&text);
                    }
                }
                ChatEvent::Tool(label) => {
                    if let Some(turn) = turn
                        && turn.tools.last() != Some(&label)
                    {
                        turn.tools.push(label);
                    }
                }
                ChatEvent::Failed(message) => self.error = Some(message),
                ChatEvent::Done => finished = true,
            }
        }
        if finished {
            self.running = None;
            if let Some(turn) = self.turns.last_mut() {
                turn.text = turn.text.trim().to_string();
            }
            if self
                .turns
                .last()
                .is_some_and(|t| !t.user && t.text.is_empty() && t.tools.is_empty())
                && self.error.is_none()
            {
                self.error = Some(t("side_chat.no_answer").into());
            }
        }
    }
}

fn spawn(
    mut command: Command,
    agent: String,
    tx: Sender<ChatEvent>,
    slot: Arc<Mutex<Option<Child>>>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let spawned = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                let _ = tx.send(ChatEvent::Failed(tf("side_chat.start_failed", &[("error", &e)])));
                let _ = tx.send(ChatEvent::Done);
                ctx.request_repaint();
                return;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(child);
        }
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(stderr) = stderr {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    text = line;
                }
            }
            text
        });
        if let Some(stdout) = stdout {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let events = if agent == "codex" {
                    parse_codex(&line)
                } else {
                    parse_claude(&line)
                };
                for event in events {
                    let _ = tx.send(event);
                }
                ctx.request_repaint();
            }
        }
        let status = slot
            .lock()
            .ok()
            .and_then(|mut c| c.as_mut().and_then(|c| c.wait().ok()));
        let last_error = errors.join().unwrap_or_default();
        if status.is_some_and(|s| !s.success()) && !last_error.trim().is_empty() {
            let _ = tx.send(ChatEvent::Failed(last_error.trim().to_string()));
        }
        let _ = tx.send(ChatEvent::Done);
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_stream() {
        let init = r#"{"type":"system","subtype":"init","session_id":"abc"}"#;
        assert_eq!(parse_claude(init), vec![ChatEvent::Session("abc".into())]);
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Oi"}}}"#;
        assert_eq!(parse_claude(delta), vec![ChatEvent::Delta("Oi".into())]);
        let message = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Pronto"},{"type":"tool_use","name":"mcp__sooth__edit_drawing","input":{}}]}}"#;
        assert_eq!(
            parse_claude(message),
            vec![
                ChatEvent::Message("Pronto".into()),
                ChatEvent::Tool(tool_label("edit_drawing"))
            ]
        );
        let failure = r#"{"type":"result","is_error":true,"result":"sem login","session_id":"abc"}"#;
        assert_eq!(
            parse_claude(failure),
            vec![ChatEvent::Session("abc".into()), ChatEvent::Failed("sem login".into())]
        );
    }

    #[test]
    fn parses_codex_stream() {
        assert_eq!(
            parse_codex(r#"{"type":"thread.started","thread_id":"t1"}"#),
            vec![ChatEvent::Session("t1".into())]
        );
        assert_eq!(
            parse_codex(r#"{"type":"item.completed","item":{"type":"agent_message","text":"Feito"}}"#),
            vec![ChatEvent::Message("Feito".into())]
        );
    }

    #[test]
    fn accumulates_turn_text() {
        let mut chat = SideChat::default();
        let (tx, rx) = channel();
        chat.turns.push(ChatTurn::default());
        chat.running = Some(Running {
            child: Arc::new(Mutex::new(None)),
            rx,
            streamed: false,
        });
        for event in [
            ChatEvent::Delta("Ol".into()),
            ChatEvent::Delta("á".into()),
            ChatEvent::Message("Olá".into()),
            ChatEvent::Tool("Lendo o desenho".into()),
            ChatEvent::Message(String::new()),
            ChatEvent::Delta("Pronto".into()),
            ChatEvent::Done,
        ] {
            tx.send(event).unwrap();
        }
        chat.poll();
        assert!(!chat.running());
        assert_eq!(chat.turns[0].text, "Olá\n\nPronto");
        assert_eq!(chat.turns[0].tools, vec!["Lendo o desenho"]);
    }
}
