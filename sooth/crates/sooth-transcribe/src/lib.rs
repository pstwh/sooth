mod i18n;
pub mod local;

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use ureq::Agent;

#[derive(Debug, thiserror::Error)]
pub enum TranscribeError {
    #[error("{}", crate::i18n::tf("transcribe.unreachable", &[("url", &.0)]))]
    Unreachable(String),
    #[error("{}", crate::i18n::tf("transcribe.not_ready", &[("status", &.0)]))]
    NotReady(u16),
    #[error("{}", crate::i18n::tf("transcribe.failed", &[("status", &.0), ("detail", &.1)]))]
    Failed(u16, String),
    #[error("{0}")]
    Other(String),
    #[error("{}", crate::i18n::t("transcribe.empty"))]
    Empty,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, TranscribeError>;

#[derive(Debug, Clone, Deserialize)]
pub struct Chunk {
    #[serde(default)]
    pub timestamp: Vec<f64>,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Transcription {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub chunks: Vec<Chunk>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub audio_duration_s: f64,
    #[serde(default)]
    pub realtime_factor: f64,
}

impl Transcription {
    pub fn formatted(&self) -> String {
        if self.chunks.is_empty() {
            return self.text.trim().to_string();
        }
        self.chunks
            .iter()
            .filter(|c| !c.text.trim().is_empty())
            .map(|c| {
                let start = c.timestamp.first().copied().unwrap_or(0.0).max(0.0) as u64;
                format!("[{:02}:{:02}] {}", start / 60, start % 60, c.text.trim())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone)]
pub struct Transcriber {
    base_url: String,
    quick: Agent,
    slow: Agent,
}

impl Transcriber {
    pub fn new(base_url: &str) -> Self {
        let build = |timeout: u64| -> Agent {
            Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(timeout)))
                .http_status_as_error(false)
                .build()
                .into()
        };
        Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            quick: build(5),
            slow: build(3 * 60 * 60),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn health(&self) -> Result<String> {
        let mut response = self
            .quick
            .get(format!("{}/health", self.base_url))
            .call()
            .map_err(|_| TranscribeError::Unreachable(self.base_url.clone()))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(TranscribeError::NotReady(status));
        }
        #[derive(Deserialize)]
        struct Health {
            #[serde(default)]
            model: String,
        }
        let health: Health = response
            .body_mut()
            .read_json()
            .map_err(|e| TranscribeError::Other(e.to_string()))?;
        Ok(health.model)
    }

    pub fn transcribe_file(&self, path: &Path, language: &str) -> Result<Transcription> {
        self.health()?;
        let data = std::fs::read(path)?;
        let boundary = format!("sooth-{:x}", std::process::id() as u64 ^ data.len() as u64);
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "audio.ogg".into());
        let mut body = Vec::with_capacity(data.len() + 512);
        if !language.is_empty() {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{language}\r\n")
                    .as_bytes(),
            );
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let mut response = self
            .slow
            .post(format!("{}/transcribe?return_timestamps=true", self.base_url))
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..])
            .map_err(|e| TranscribeError::Other(e.to_string()))?;
        let status = response.status().as_u16();
        if status != 200 {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            return Err(TranscribeError::Failed(status, text.chars().take(600).collect()));
        }
        response
            .body_mut()
            .with_config()
            .limit(256 * 1024 * 1024)
            .read_json()
            .map_err(|e| TranscribeError::Other(e.to_string()))
    }
}
