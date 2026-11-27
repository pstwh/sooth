use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use crate::{Result, TranscribeError, Transcriber};

pub const DEFAULT_MODEL: &str = "ggml-org/Qwen3-ASR-1.7B-GGUF:Q8_0";
pub const SMALL_MODEL: &str = "ggml-org/Qwen3-ASR-0.6B-GGUF:Q8_0";

const API_PORT: u16 = 18765;
const LLAMA_PORT: u16 = 18766;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(8);
const POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfig {
    pub model: String,
    pub llama_bin: String,
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn search_directories() -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        directories.push(PathBuf::from(home).join(".local").join("bin"));
    }
    directories.push(PathBuf::from("/usr/local/bin"));
    directories
}

fn find_in_directories(name: &str, directories: &[PathBuf]) -> Option<PathBuf> {
    directories
        .iter()
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

pub fn find_llama_server(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        return path.is_file().then_some(path);
    }
    find_in_directories(&executable("llama-server"), &search_directories())
}

fn find_asr_server() -> Option<PathBuf> {
    let name = executable("sooth-asr-server");
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|directory| directory.join(&name)))
        .filter(|candidate| candidate.is_file());
    sibling.or_else(|| find_in_directories(&name, &search_directories()))
}

fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("asr-local.log")
}

fn log_tail(path: &Path) -> String {
    let content = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = content.lines().filter(|line| !line.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
    let skipped = tail.chars().count().saturating_sub(500);
    tail.chars().skip(skipped).collect()
}

pub struct LocalServer {
    data_dir: PathBuf,
    config: Option<LocalConfig>,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

impl LocalServer {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            config: None,
            child: None,
            stdin: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    pub fn ensure_ready(&mut self, config: &LocalConfig, cancelled: &dyn Fn() -> bool) -> Result<Transcriber> {
        let transcriber = Transcriber::new(&format!("http://127.0.0.1:{API_PORT}"));
        if self.config.as_ref() != Some(config) {
            self.stop();
        }
        self.discard_exited();
        if self.child.is_none() {
            if transcriber.health().is_ok_and(|model| model == config.model) {
                return Ok(transcriber);
            }
            self.spawn(config)?;
        }
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if cancelled() {
                self.stop();
                return Err(TranscribeError::Other("transcrição cancelada".into()));
            }
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                self.stop();
                return Err(TranscribeError::Other(format!(
                    "servidor local encerrou ({status}): {}",
                    log_tail(&log_path(&self.data_dir))
                )));
            }
            if transcriber.health().is_ok() {
                return Ok(transcriber);
            }
            if Instant::now() >= deadline {
                self.stop();
                return Err(TranscribeError::Other("servidor local não ficou pronto a tempo".into()));
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    fn discard_exited(&mut self) {
        let exited = self
            .child
            .as_mut()
            .is_some_and(|child| !matches!(child.try_wait(), Ok(None)));
        if exited {
            self.stop();
        }
    }

    fn spawn(&mut self, config: &LocalConfig) -> Result<()> {
        let llama = find_llama_server(&config.llama_bin).ok_or_else(|| {
            TranscribeError::Other(
                "llama-server não encontrado: instale o llama.cpp ou informe o caminho em Ajustes".into(),
            )
        })?;
        let server = find_asr_server()
            .ok_or_else(|| TranscribeError::Other("sooth-asr-server não encontrado ao lado do app".into()))?;
        std::fs::create_dir_all(&self.data_dir)?;
        let log = File::create(log_path(&self.data_dir))?;
        let mut command = Command::new(server);
        command
            .args(["-host", "127.0.0.1", "-port", &API_PORT.to_string()])
            .args(["-llama-port", &LLAMA_PORT.to_string(), "-model", &config.model])
            .arg("-llama-bin")
            .arg(llama)
            .arg("-exit-on-stdin-eof")
            .stdin(Stdio::piped())
            .stdout(log.try_clone()?)
            .stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        self.stdin = child.stdin.take();
        self.child = Some(child);
        self.config = Some(config.clone());
        Ok(())
    }

    pub fn stop(&mut self) {
        self.stdin.take();
        self.config = None;
        let Some(mut child) = self.child.take() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        while Instant::now() < deadline {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_llama_path_must_exist() {
        let missing = std::env::temp_dir().join("sooth-no-such-llama-server");
        assert_eq!(find_llama_server(missing.to_str().unwrap()), None);
        let existing = std::env::current_exe().unwrap();
        assert_eq!(find_llama_server(existing.to_str().unwrap()), Some(existing));
    }

    #[test]
    fn log_tail_keeps_last_lines() {
        let path = std::env::temp_dir().join(format!("sooth-log-tail-{}.log", std::process::id()));
        std::fs::write(&path, "one\n\ntwo\nthree\nfour\nfive\n").unwrap();
        assert_eq!(log_tail(&path), "two | three | four | five");
        std::fs::remove_file(&path).unwrap();
    }
}
