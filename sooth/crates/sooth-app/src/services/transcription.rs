use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use sooth_transcribe::Transcriber;
use sooth_transcribe::local::{LocalConfig, LocalServer};

use super::{AppEvent, Events};
use crate::i18n::t;
use crate::settings::AudioSettings;

const LOCAL_IDLE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct Job {
    pub audio: String,
    pub path: PathBuf,
}

#[derive(Clone, Default)]
pub struct QueueStatus {
    pub current: Option<String>,
    pub pending: Vec<String>,
    pub local_starting: bool,
    pub last_error: Option<String>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    status: QueueStatus,
}

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    settings: Mutex<AudioSettings>,
    data_dir: PathBuf,
    events: Events,
}

#[derive(Clone)]
pub struct TranscriptionQueue {
    inner: Arc<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl TranscriptionQueue {
    pub fn start(settings: AudioSettings, data_dir: PathBuf, events: Events) -> Self {
        let inner = Arc::new(Inner {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            settings: Mutex::new(settings),
            data_dir,
            events,
        });
        let worker = inner.clone();
        std::thread::Builder::new()
            .name("transcription".into())
            .spawn(move || run(worker))
            .expect("spawn transcription thread");
        Self { inner }
    }

    pub fn set_settings(&self, settings: AudioSettings) {
        *lock(&self.inner.settings) = settings;
    }

    pub fn enqueue(&self, job: Job) -> bool {
        let mut state = lock(&self.inner.state);
        if state.status.current.as_deref() == Some(job.audio.as_str())
            || state.queue.iter().any(|j| j.audio == job.audio)
        {
            return false;
        }
        state.status.pending.push(job.audio.clone());
        state.queue.push_back(job);
        drop(state);
        self.inner.wake.notify_one();
        self.inner.events.send(AppEvent::TranscriptionProgress);
        true
    }

    pub fn status(&self) -> QueueStatus {
        lock(&self.inner.state).status.clone()
    }
}

fn run(inner: Arc<Inner>) {
    let mut local = LocalServer::new(inner.data_dir.clone());
    loop {
        let job = {
            let mut state = lock(&inner.state);
            loop {
                if let Some(job) = state.queue.pop_front() {
                    state.status.pending.retain(|p| p != &job.audio);
                    state.status.current = Some(job.audio.clone());
                    break Some(job);
                }
                state.status.current = None;
                let (guard, timeout) = inner
                    .wake
                    .wait_timeout(state, LOCAL_IDLE)
                    .unwrap_or_else(|e| e.into_inner());
                state = guard;
                if timeout.timed_out() && state.queue.is_empty() {
                    break None;
                }
            }
        };
        let Some(job) = job else {
            local.stop();
            continue;
        };
        inner.events.send(AppEvent::TranscriptionProgress);
        let settings = lock(&inner.settings).clone();
        let transcriber = if settings.stt_mode == "local" {
            lock(&inner.state).status.local_starting = true;
            inner.events.send(AppEvent::TranscriptionProgress);
            let config = LocalConfig {
                model: settings.local_model.clone(),
                llama_bin: settings.llama_bin.clone(),
            };
            let result = local.ensure_ready(&config, &|| false);
            lock(&inner.state).status.local_starting = false;
            result
        } else {
            Ok(Transcriber::new(&settings.stt_url))
        };
        let outcome = transcriber
            .and_then(|transcriber| transcriber.transcribe_file(&job.path, &settings.stt_language))
            .map_err(|e| e.to_string());
        match outcome {
            Ok(result) => {
                let text = result.formatted();
                if text.trim().is_empty() {
                    inner.events.send(AppEvent::TranscriptionFailed {
                        audio: job.audio,
                        error: t("transcription.empty").into(),
                    });
                } else {
                    lock(&inner.state).status.last_error = None;
                    inner.events.send(AppEvent::Transcribed { audio: job.audio, text });
                }
            }
            Err(error) => {
                lock(&inner.state).status.last_error = Some(error.clone());
                inner.events.send(AppEvent::TranscriptionFailed {
                    audio: job.audio,
                    error,
                });
            }
        }
        lock(&inner.state).status.current = None;
        inner.events.send(AppEvent::TranscriptionProgress);
    }
}
