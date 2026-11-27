#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use ureq::Agent;

#[derive(Clone)]
pub struct LlamaConfig {
    pub bin_path: String,
    pub model: String,
    pub ngl: i64,
    pub port: u16,
    pub ctx_size: i64,
    pub url: Option<String>,
}

#[derive(Clone, Default)]
pub struct ChildHandle(Arc<Mutex<Option<Child>>>);

impl ChildHandle {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Child>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        let Some(mut child) = self.lock().take() else {
            return;
        };
        #[cfg(unix)]
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        let _ = child.kill();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
    }
}

pub struct Llama {
    config: LlamaConfig,
    child: ChildHandle,
    quick: Agent,
    slow: Agent,
}

fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("pt", "Portuguese"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("zh", "Chinese"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
    ("hi", "Hindi"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("tr", "Turkish"),
    ("vi", "Vietnamese"),
    ("id", "Indonesian"),
    ("th", "Thai"),
    ("uk", "Ukrainian"),
    ("cs", "Czech"),
];

impl Llama {
    pub fn new(config: LlamaConfig) -> Self {
        Self {
            config,
            child: ChildHandle::default(),
            quick: agent(Duration::from_secs(2)),
            slow: agent(Duration::from_secs(600)),
        }
    }

    fn base_url(&self) -> String {
        self.config
            .url
            .clone()
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", self.config.port))
    }

    pub fn child_handle(&self) -> ChildHandle {
        self.child.clone()
    }

    pub fn external(&self) -> bool {
        self.config.url.is_some()
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.external() {
            return Ok(());
        }
        let mut command = Command::new(&self.config.bin_path);
        command
            .args(["-hf", &self.config.model, "--host", "127.0.0.1"])
            .args([
                "--port",
                &self.config.port.to_string(),
                "-ngl",
                &self.config.ngl.to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        if self.config.ctx_size > 0 {
            command.args(["-c", &self.config.ctx_size.to_string()]);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let child = command.spawn().map_err(|err| {
            format!(
                "failed to start llama-server ({:?}): {err}; install llama.cpp or pass -llama-bin",
                self.config.bin_path
            )
        })?;
        eprintln!("[asr] llama-server started (pid {})", child.id());
        *self.child.lock() = Some(child);
        Ok(())
    }

    pub fn wait_ready(&mut self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(child) = self.child.lock().as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                return Err(format!("llama-server exited during startup ({status})"));
            }
            if self.healthy() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(format!("llama-server not ready after {}s", timeout.as_secs()))
    }

    pub fn healthy(&self) -> bool {
        self.quick
            .get(format!("{}/health", self.base_url()))
            .call()
            .map(|r| r.status().as_u16() == 200)
            .unwrap_or(false)
    }

    pub fn stop(&mut self) {
        self.child.stop();
    }

    pub fn transcribe_wav(&self, wav: &[u8], language: &str) -> Result<String, String> {
        let mut messages = vec![json!({
            "role": "user",
            "content": [
                {"type": "text", "text": " "},
                {"type": "input_audio", "input_audio": {
                    "data": base64::engine::general_purpose::STANDARD.encode(wav),
                    "format": "wav"
                }}
            ]
        })];
        let lowered = language.to_lowercase();
        if let Some((_, name)) = LANGUAGE_NAMES.iter().find(|(code, _)| *code == lowered) {
            messages.push(json!({"role": "assistant", "content": format!("language {name}<asr_text>")}));
        }
        let payload = json!({"messages": messages, "temperature": 0});
        let mut response = self
            .slow
            .post(format!("{}/v1/chat/completions", self.base_url()))
            .header("Content-Type", "application/json")
            .send(payload.to_string().as_bytes())
            .map_err(|e| format!("llama-server request failed: {e}"))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        if status != 200 {
            return Err(format!(
                "llama-server error {status}: {}",
                body.chars().take(500).collect::<String>()
            ));
        }
        #[derive(Deserialize)]
        struct Message {
            #[serde(default)]
            content: String,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Message,
        }
        #[derive(Deserialize)]
        struct Completion {
            #[serde(default)]
            choices: Vec<Choice>,
        }
        let completion: Completion = serde_json::from_str(&body).map_err(|e| {
            format!(
                "decode llama response: {e}: {}",
                body.chars().take(200).collect::<String>()
            )
        })?;
        completion
            .choices
            .into_iter()
            .next()
            .map(|c| c.message.content)
            .ok_or_else(|| "llama-server returned no choices".to_string())
    }
}

impl Drop for Llama {
    fn drop(&mut self) {
        self.stop();
    }
}
