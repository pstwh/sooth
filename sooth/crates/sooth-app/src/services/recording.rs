use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use sooth_audio::{MicProbe, MixMode, Recorder, RecorderError, RecorderState};
use sooth_screen::{Event as ScreenEvent, Options as ScreenOptions, Platform, ScreenRecorder};

use super::{AppEvent, Events};
use crate::settings::AudioSettings;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const FREE_GRACE: Duration = Duration::from_secs(8);
const AUDIO_FILE: &str = "audio.ogg";
const FRAMES_DIR: &str = "frames";
const PORTAL_TOKEN: &str = ".portal-token";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Manual,
    Auto,
}

#[derive(Clone, Debug, Default)]
pub struct Destination {
    pub vault_root: Option<PathBuf>,
    pub active_note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SavedRecording {
    pub vault_root: PathBuf,
    pub session: sooth_recordings::Session,
    pub origin: Origin,
    pub target_note: Option<String>,
    pub started_at: DateTime<Local>,
}

struct Current {
    origin: Origin,
    temp_path: PathBuf,
    destination: Destination,
    started_at: DateTime<Local>,
    markers: Vec<(Duration, String)>,
    id: String,
    screen: Option<ScreenRecorder>,
    frames: Arc<Mutex<Vec<sooth_recordings::Frame>>>,
}

#[derive(Default)]
struct AutoState {
    free_since: Option<Instant>,
    cooldown: bool,
}

pub struct Snapshot {
    pub state: RecorderState,
    pub origin: Option<Origin>,
    pub elapsed: Duration,
    pub mic_level: f32,
    pub sys_level: f32,
    pub has_system_audio: bool,
    pub target_note: Option<String>,
    pub screen: Option<sooth_screen::Status>,
}

pub struct RecordingService {
    recorder: Arc<Recorder>,
    current: Mutex<Option<Current>>,
    auto: Mutex<AutoState>,
    pub settings: Mutex<AudioSettings>,
    pub destination: Mutex<Destination>,
    events: Events,
    temp_root: PathBuf,
    shutdown: AtomicBool,
    pub auto_detect_error: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn remove_temp(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
}

impl RecordingService {
    pub fn start(temp_root: PathBuf, settings: AudioSettings, events: Events) -> Arc<Self> {
        let service = Arc::new(Self {
            recorder: Arc::new(Recorder::new()),
            current: Mutex::new(None),
            auto: Mutex::new(AutoState::default()),
            settings: Mutex::new(settings),
            destination: Mutex::new(Destination::default()),
            events,
            temp_root,
            shutdown: AtomicBool::new(false),
            auto_detect_error: Mutex::new(None),
        });
        let worker = service.clone();
        std::thread::Builder::new()
            .name("autorecord".into())
            .spawn(move || worker.auto_loop())
            .expect("spawn autorecord thread");
        service
    }

    pub fn snapshot(&self) -> Snapshot {
        let current = lock(&self.current);
        let levels = self.recorder.levels();
        Snapshot {
            state: self.recorder.state(),
            origin: current.as_ref().map(|c| c.origin),
            elapsed: self.recorder.elapsed(),
            mic_level: levels.mic(),
            sys_level: levels.sys(),
            has_system_audio: self.recorder.has_system_audio(),
            target_note: current.as_ref().and_then(|c| c.destination.active_note.clone()),
            screen: current
                .as_ref()
                .and_then(|c| c.screen.as_ref())
                .map(ScreenRecorder::status),
        }
    }

    pub fn is_idle(&self) -> bool {
        self.recorder.state() == RecorderState::Idle
    }

    pub fn start_manual(&self) -> Result<(), String> {
        self.begin(Origin::Manual)
    }

    fn begin(&self, origin: Origin) -> Result<(), String> {
        let mut current = lock(&self.current);
        if current.is_some() {
            return Err(RecorderError::Busy.to_string());
        }
        let destination = lock(&self.destination).clone();
        if destination.vault_root.is_none() {
            return Err("Abra um cofre antes de gravar.".into());
        }
        let mode = MixMode::from_setting(&lock(&self.settings).mix_mode);
        let started_at = Local::now();
        let dir = self.temp_root.join(started_at.format("%Y%m%d-%H%M%S").to_string());
        let temp_path = self.recorder.start(&dir, mode).map_err(|e| e.to_string())?;
        let id = sooth_recordings::new_id(started_at);
        let _ = std::fs::create_dir_all(sooth_recordings::dir(&id));
        let frames = Arc::new(Mutex::new(Vec::new()));
        let capture = {
            let settings = lock(&self.settings);
            match origin {
                Origin::Auto => settings.screen_auto,
                Origin::Manual => settings.screen_manual,
            }
        };
        let screen = capture
            .then(|| self.start_screen(sooth_recordings::dir(&id).join(FRAMES_DIR), frames.clone()))
            .flatten();
        *current = Some(Current {
            origin,
            temp_path,
            destination,
            started_at,
            markers: Vec::new(),
            id,
            screen,
            frames,
        });
        drop(current);
        self.events.send(AppEvent::RecordingChanged);
        Ok(())
    }

    fn start_screen(&self, dir: PathBuf, frames: Arc<Mutex<Vec<sooth_recordings::Frame>>>) -> Option<ScreenRecorder> {
        if sooth_screen::platform() == Platform::Unsupported {
            return None;
        }
        let token_path = sooth_recordings::root().join(PORTAL_TOKEN);
        let mut options = ScreenOptions::new(dir);
        options.restore_token = std::fs::read_to_string(&token_path)
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let recorder = self.recorder.clone();
        let clock = move || (recorder.state() == RecorderState::Recording).then(|| recorder.elapsed());
        let events = self.events.clone();
        let on_event = move |event: ScreenEvent| match event {
            ScreenEvent::Saved(frame) => {
                let file = frame
                    .path
                    .file_name()
                    .map(|name| format!("{FRAMES_DIR}/{}", name.to_string_lossy()))
                    .unwrap_or_default();
                lock(&frames).push(sooth_recordings::Frame {
                    at_ms: frame.at_ms.max(0) as u64,
                    file,
                    screen: frame.screen,
                    width: frame.width,
                    height: frame.height,
                });
                events.send(AppEvent::RecordingChanged);
            }
            ScreenEvent::RestoreToken(token) => {
                if let Some(parent) = token_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&token_path, token);
            }
            ScreenEvent::LowDisk => events.send(AppEvent::RecordingError(
                "Pouco espaço em disco: a captura de tela foi pausada.".into(),
            )),
            ScreenEvent::Failed(message) => {
                events.send(AppEvent::RecordingError(format!("Captura de tela: {message}")))
            }
            ScreenEvent::Started { .. } => events.send(AppEvent::RecordingChanged),
        };
        Some(ScreenRecorder::start(options, clock, on_event))
    }

    pub fn stop(&self) -> Result<(), String> {
        self.finish(false)
    }

    pub fn discard(&self) -> Result<(), String> {
        self.finish(true)
    }

    fn finish(&self, discard: bool) -> Result<(), String> {
        let Some(current) = lock(&self.current).take() else {
            return Ok(());
        };
        {
            let mut auto = lock(&self.auto);
            auto.cooldown = true;
            auto.free_since = None;
        }
        if let Some(screen) = &current.screen {
            screen.stop();
        }
        let result = self.recorder.stop();
        self.events.send(AppEvent::RecordingChanged);
        let (path, duration) = match &result {
            Ok(r) => (r.path.clone(), r.duration),
            Err(_) => (current.temp_path.clone(), Duration::ZERO),
        };
        let min_seconds = lock(&self.settings).min_seconds.max(0) as u64;
        let too_short = current.origin == Origin::Auto && duration.as_secs() < min_seconds;
        if discard || too_short || result.is_err() {
            remove_temp(&path);
            let _ = sooth_recordings::delete(&current.id);
            if too_short && !discard {
                self.events.send(AppEvent::RecordingDiscarded {
                    seconds: duration.as_secs() as i64,
                });
            }
            return result.map(|_| ()).map_err(|e| e.to_string());
        }
        let Some(root) = current.destination.vault_root.clone() else {
            return Err("Cofre indisponível".into());
        };
        let id = current.id.clone();
        let mut session = sooth_recordings::Session::new(
            &id,
            if current.origin == Origin::Auto {
                "auto"
            } else {
                "manual"
            },
            current.started_at,
        );
        session.duration_ms = duration.as_millis() as u64;
        session.audio = vec![AUDIO_FILE.to_string()];
        session.vault = Some(root.to_string_lossy().to_string());
        session.frames = lock(&current.frames).clone();
        session.frames.sort_by_key(|f| (f.at_ms, f.screen));
        session.markers = current
            .markers
            .iter()
            .map(|(at, label)| sooth_recordings::Marker {
                at_ms: at.as_millis() as u64,
                label: label.clone(),
            })
            .collect();
        let target = session.dir().join(AUDIO_FILE);
        let events = self.events.clone();
        std::thread::spawn(move || {
            if let Err(err) = std::fs::create_dir_all(session.dir()) {
                events.send(AppEvent::RecordingError(format!(
                    "Não foi possível criar a pasta da gravação: {err}. O arquivo continua em {}",
                    path.display()
                )));
                return;
            }
            let moved = std::fs::rename(&path, &target).is_ok()
                || (std::fs::copy(&path, &target).is_ok() && {
                    remove_temp(&path);
                    true
                });
            if !moved {
                events.send(AppEvent::RecordingError(format!(
                    "Não foi possível mover a gravação. O arquivo continua em {}",
                    path.display()
                )));
                return;
            }
            if let Some(dir) = path.parent() {
                let _ = std::fs::remove_dir(dir);
            }
            if let Err(err) = sooth_recordings::save(&session) {
                events.send(AppEvent::RecordingError(format!(
                    "Não foi possível salvar a gravação: {err}"
                )));
                return;
            }
            events.send(AppEvent::RecordingSaved(Box::new(SavedRecording {
                vault_root: root,
                session,
                origin: current.origin,
                target_note: current.destination.active_note,
                started_at: current.started_at,
            })));
        });
        Ok(())
    }

    pub fn toggle(&self) -> Result<(), String> {
        if self.is_idle() {
            self.start_manual()
        } else {
            self.stop()
        }
    }

    pub fn pause(&self) -> Result<(), String> {
        let result = self.recorder.pause().map_err(|e| e.to_string());
        self.events.send(AppEvent::RecordingChanged);
        result
    }

    pub fn resume(&self) -> Result<(), String> {
        let result = self.recorder.resume().map_err(|e| e.to_string());
        self.events.send(AppEvent::RecordingChanged);
        result
    }

    pub fn add_marker(&self, label: &str) -> Result<Duration, String> {
        let elapsed = self.recorder.elapsed();
        let mut current = lock(&self.current);
        let current = current.as_mut().ok_or_else(|| RecorderError::Idle.to_string())?;
        current.markers.push((elapsed, label.to_string()));
        Ok(elapsed)
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.finish(false);
    }

    fn auto_loop(self: Arc<Self>) {
        let probe = MicProbe::new();
        while !self.shutdown.load(Ordering::Relaxed) {
            std::thread::sleep(POLL_INTERVAL);
            if !lock(&self.settings).auto_record {
                continue;
            }
            if lock(&self.destination).vault_root.is_none() {
                continue;
            }
            match probe.mic_busy() {
                Ok(busy) => {
                    *lock(&self.auto_detect_error) = None;
                    self.tick(busy);
                }
                Err(err) => {
                    *lock(&self.auto_detect_error) = Some(err.to_string());
                }
            }
        }
    }

    fn tick(&self, busy: bool) {
        let origin = lock(&self.current).as_ref().map(|c| c.origin);
        match origin {
            None => {
                let mut auto = lock(&self.auto);
                if auto.cooldown {
                    if !busy {
                        auto.cooldown = false;
                    }
                    return;
                }
                drop(auto);
                if busy && let Err(err) = self.begin(Origin::Auto) {
                    self.events.send(AppEvent::RecordingError(err));
                    lock(&self.auto).cooldown = true;
                }
            }
            Some(Origin::Manual) => {}
            Some(Origin::Auto) => {
                let mut auto = lock(&self.auto);
                if busy {
                    auto.free_since = None;
                    return;
                }
                let since = *auto.free_since.get_or_insert_with(Instant::now);
                drop(auto);
                if since.elapsed() >= FREE_GRACE
                    && let Err(err) = self.finish(false)
                {
                    self.events.send(AppEvent::RecordingError(err));
                }
            }
        }
    }
}
