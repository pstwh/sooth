use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use oggopus::OggOpusWriter;

use crate::i18n::t;
use crate::{capture, devices, mixer};

const STEREO_BITRATE: i32 = 48_000;
const MONO_BITRATE: i32 = 32_000;

#[derive(Debug, thiserror::Error)]
pub enum RecorderError {
    #[error("{}", crate::i18n::t("audio.busy"))]
    Busy,
    #[error("{}", crate::i18n::t("audio.idle"))]
    Idle,
    #[error("{}", crate::i18n::t("audio.no_microphone"))]
    NoMicrophone,
    #[error("{}", crate::i18n::tf("audio.capture_failed", &[("error", &.0)]))]
    Capture(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixMode {
    StereoSplit,
    MonoSum,
}

impl MixMode {
    pub fn from_setting(value: &str) -> Self {
        if value == "mono_sum" {
            Self::MonoSum
        } else {
            Self::StereoSplit
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::StereoSplit => "stereo_split",
            Self::MonoSum => "mono_sum",
        }
    }

    fn channels(self) -> usize {
        match self {
            Self::StereoSplit => 2,
            Self::MonoSum => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderState {
    Idle,
    Recording,
    Paused,
}

#[derive(Default)]
pub struct Levels {
    mic: Arc<AtomicU32>,
    sys: Arc<AtomicU32>,
}

impl Levels {
    pub fn mic(&self) -> f32 {
        f32::from_bits(self.mic.load(Ordering::Relaxed))
    }

    pub fn sys(&self) -> f32 {
        f32::from_bits(self.sys.load(Ordering::Relaxed))
    }
}

pub struct RecordingResult {
    pub path: PathBuf,
    pub duration: Duration,
}

struct Active {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    captures: Vec<JoinHandle<()>>,
    writer: JoinHandle<std::io::Result<PathBuf>>,
    path: PathBuf,
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    has_system_audio: bool,
}

impl Active {
    fn elapsed(&self) -> Duration {
        let end = self.paused_at.unwrap_or_else(Instant::now);
        end.duration_since(self.started_at).saturating_sub(self.paused_total)
    }
}

#[derive(Default)]
pub struct Recorder {
    active: Mutex<Option<Active>>,
    levels: Levels,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    pub fn state(&self) -> RecorderState {
        match self.active.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            None => RecorderState::Idle,
            Some(a) if a.paused_at.is_some() => RecorderState::Paused,
            Some(_) => RecorderState::Recording,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(Active::elapsed)
            .unwrap_or_default()
    }

    pub fn has_system_audio(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|a| a.has_system_audio)
    }

    pub fn start(&self, dir: &Path, mode: MixMode) -> Result<PathBuf, RecorderError> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(RecorderError::Busy);
        }
        let mic_source = devices::default_microphone().ok_or(RecorderError::NoMicrophone)?;
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let path = dir.join("session.ogg");

        let mic = capture::start(
            &mic_source,
            t("audio.stream_microphone"),
            stop.clone(),
            paused.clone(),
            self.levels.mic.clone(),
        )
        .map_err(RecorderError::Capture)?;
        let sys = devices::default_monitor().and_then(|monitor| {
            capture::start(
                &monitor,
                t("audio.stream_system"),
                stop.clone(),
                paused.clone(),
                self.levels.sys.clone(),
            )
            .ok()
        });

        let has_system_audio = sys.is_some();
        let (channels, bitrate) = match (&sys, mode) {
            (Some(_), MixMode::StereoSplit) => (mode.channels(), STEREO_BITRATE),
            _ => (1, MONO_BITRATE),
        };
        let writer = match OggOpusWriter::create(&path, channels, bitrate) {
            Ok(writer) => writer,
            Err(err) => {
                stop.store(true, Ordering::Relaxed);
                return Err(err.into());
            }
        };
        let mut captures = vec![mic.thread];
        let mic_rx = mic.receiver;
        let writer_thread = match sys {
            Some(sys) => {
                captures.push(sys.thread);
                let sys_rx = sys.receiver;
                std::thread::spawn(move || mixer::run_mixed(mic_rx, sys_rx, mode, writer))
            }
            None => std::thread::spawn(move || mixer::run_mono(mic_rx, writer)),
        };
        *guard = Some(Active {
            stop,
            paused,
            captures,
            writer: writer_thread,
            path: path.clone(),
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
            has_system_audio,
        });
        Ok(path)
    }

    pub fn pause(&self) -> Result<(), RecorderError> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.as_mut().ok_or(RecorderError::Idle)?;
        if active.paused_at.is_none() {
            active.paused.store(true, Ordering::Relaxed);
            active.paused_at = Some(Instant::now());
        }
        Ok(())
    }

    pub fn resume(&self) -> Result<(), RecorderError> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.as_mut().ok_or(RecorderError::Idle)?;
        if let Some(paused_at) = active.paused_at.take() {
            active.paused_total += paused_at.elapsed();
            active.paused.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<RecordingResult, RecorderError> {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or(RecorderError::Idle)?;
        let duration = active.elapsed();
        active.stop.store(true, Ordering::Relaxed);
        for capture in active.captures {
            let _ = capture.join();
        }
        let path = match active.writer.join() {
            Ok(result) => result?,
            Err(_) => active.path,
        };
        Ok(RecordingResult { path, duration })
    }
}
