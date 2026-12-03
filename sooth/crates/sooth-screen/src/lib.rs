mod detect;
mod disk;
mod encode;
mod frame;
#[cfg(windows)]
mod gdi;
mod i18n;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod pwlib;
mod source;
#[cfg(target_os = "linux")]
mod x11;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::i18n::tf;

pub use detect::{Detector, Tuning, Verdict};
pub use disk::free_bytes;
pub use frame::{Frame, PixelOrder, Thumb};
pub use source::{Platform, platform, portal_problem};

pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
pub const MIN_FREE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_GRAB_FAILURES: u32 = 3;
const WAIT_SLICE: Duration = Duration::from_millis(100);

pub struct Options {
    pub dir: PathBuf,
    pub restore_token: Option<String>,
    pub interval: Duration,
    pub min_free_bytes: u64,
}

impl Options {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            restore_token: None,
            interval: SAMPLE_INTERVAL,
            min_free_bytes: MIN_FREE_BYTES,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SavedFrame {
    pub screen: u32,
    pub at_ms: i64,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub hash: u64,
}

#[derive(Clone, Debug)]
pub enum Event {
    Started { backend: &'static str },
    Saved(SavedFrame),
    RestoreToken(String),
    LowDisk,
    Failed(String),
}

type Gate = Arc<Mutex<bool>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Capturing { saved: usize },
    Stopped,
}

#[derive(Default)]
struct Progress {
    phase: AtomicU8,
    saved: AtomicUsize,
}

const PHASE_STARTING: u8 = 0;
const PHASE_CAPTURING: u8 = 1;
const PHASE_STOPPED: u8 = 2;

impl Progress {
    fn set(&self, phase: u8) {
        self.phase.store(phase, Ordering::Relaxed);
    }

    fn status(&self) -> Status {
        match self.phase.load(Ordering::Relaxed) {
            PHASE_STARTING => Status::Starting,
            PHASE_CAPTURING => Status::Capturing {
                saved: self.saved.load(Ordering::Relaxed),
            },
            _ => Status::Stopped,
        }
    }
}

fn closed(gate: &Gate) -> bool {
    *gate.lock().unwrap_or_else(|e| e.into_inner())
}

struct Emitter<E> {
    gate: Gate,
    on_event: E,
}

impl<E: FnMut(Event)> Emitter<E> {
    fn emit(&mut self, event: Event) -> bool {
        let stopped = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if *stopped {
            return false;
        }
        (self.on_event)(event);
        true
    }

    fn commit(&mut self, write: impl FnOnce() -> std::io::Result<Event>) -> Option<std::io::Result<()>> {
        let stopped = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if *stopped {
            return None;
        }
        Some(write().map(|event| (self.on_event)(event)))
    }
}

#[derive(Default)]
struct Screen {
    detector: Detector,
    frame: Option<Frame>,
    thumb: Option<Thumb>,
}

pub struct ScreenRecorder {
    gate: Gate,
    progress: Arc<Progress>,
}

impl ScreenRecorder {
    pub fn start<C, E>(options: Options, clock: C, on_event: E) -> Self
    where
        C: Fn() -> Option<Duration> + Send + 'static,
        E: FnMut(Event) + Send + 'static,
    {
        let gate: Gate = Arc::new(Mutex::new(false));
        let progress = Arc::new(Progress::default());
        let emitter = Emitter {
            gate: gate.clone(),
            on_event,
        };
        let thread_progress = progress.clone();
        let spawned = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                run(options, clock, emitter, &thread_progress);
                thread_progress.set(PHASE_STOPPED);
            });
        if spawned.is_err() {
            *gate.lock().unwrap_or_else(|e| e.into_inner()) = true;
            progress.set(PHASE_STOPPED);
        }
        Self { gate, progress }
    }

    pub fn status(&self) -> Status {
        self.progress.status()
    }

    pub fn stop(&self) {
        *self.gate.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }
}

impl Drop for ScreenRecorder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait(gate: &Gate, until: Instant) -> bool {
    loop {
        if closed(gate) {
            return false;
        }
        let now = Instant::now();
        if now >= until {
            return true;
        }
        std::thread::sleep((until - now).min(WAIT_SLICE));
    }
}

fn run<C, E>(options: Options, clock: C, mut emitter: Emitter<E>, progress: &Progress)
where
    C: Fn() -> Option<Duration>,
    E: FnMut(Event),
{
    let gate = emitter.gate.clone();
    let opened = source::open(options.restore_token.as_deref(), &|| closed(&gate));
    let source::Opened {
        mut source,
        restore_token,
    } = match opened {
        Ok(opened) => opened,
        Err(err) => {
            emitter.emit(Event::Failed(err));
            return;
        }
    };
    if let Some(token) = restore_token
        && !emitter.emit(Event::RestoreToken(token))
    {
        return;
    }
    if !emitter.emit(Event::Started {
        backend: source.backend(),
    }) {
        return;
    }
    progress.set(PHASE_CAPTURING);
    let started = Instant::now();
    let mut next = started;
    let mut screens: Vec<Screen> = Vec::new();
    let mut failures = 0;
    let mut low_disk = false;
    loop {
        next += options.interval;
        if next < Instant::now() {
            next = Instant::now() + options.interval;
        }
        if !wait(&emitter.gate, next) {
            return;
        }
        let Some(elapsed) = clock() else { continue };
        if !source.skips_unchanged() {
            for screen in &mut screens {
                screen.frame = None;
            }
        }
        let frames = match source.grab() {
            Ok(frames) => {
                failures = 0;
                frames
            }
            Err(err) => {
                failures += 1;
                if failures >= MAX_GRAB_FAILURES {
                    emitter.emit(Event::Failed(err));
                    return;
                }
                continue;
            }
        };
        for (index, frame) in frames.into_iter().enumerate() {
            if screens.len() <= index {
                screens.resize_with(index + 1, Screen::default);
            }
            let screen = &mut screens[index];
            if let Some(frame) = frame {
                screen.thumb = Some(frame.thumbnail());
                screen.frame = Some(frame);
            }
            let (Some(thumb), Some(frame)) = (&screen.thumb, &screen.frame) else {
                continue;
            };
            if screen.detector.observe(started.elapsed(), thumb) != Verdict::Keep {
                continue;
            }
            if free_bytes(&options.dir).is_some_and(|bytes| bytes < options.min_free_bytes) {
                if !low_disk && !emitter.emit(Event::LowDisk) {
                    return;
                }
                low_disk = true;
                continue;
            }
            low_disk = false;
            let Ok(encoded) = encode::encode(frame) else { continue };
            let at_ms = elapsed.as_millis() as i64;
            let path = options.dir.join(format!("{at_ms:09}-{index}.webp"));
            let saved = SavedFrame {
                screen: index as u32,
                at_ms,
                path: path.clone(),
                width: encoded.width,
                height: encoded.height,
                bytes: encoded.bytes.len() as u64,
                hash: thumb.difference_hash(),
            };
            let outcome = emitter.commit(|| {
                std::fs::create_dir_all(&options.dir)?;
                std::fs::write(&path, &encoded.bytes)?;
                Ok(Event::Saved(saved))
            });
            match outcome {
                None => return,
                Some(Ok(())) => {
                    progress.saved.fetch_add(1, Ordering::Relaxed);
                }
                Some(Err(err)) => {
                    emitter.emit(Event::Failed(tf("screen.save_failed", &[("error", &err)])));
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    #[test]
    fn captures_current_display_when_requested() {
        let Some(dir) = std::env::var_os("SOOTH_SCREEN_TEST_DIR").map(PathBuf::from) else {
            return;
        };
        let seconds: u64 = std::env::var("SOOTH_SCREEN_TEST_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(6);
        let started = Instant::now();
        let saved = Arc::new(Mutex::new(Vec::new()));
        let sink = saved.clone();
        let mut options = Options::new(dir);
        options.interval = Duration::from_millis(500);
        options.min_free_bytes = 0;
        let recorder = ScreenRecorder::start(
            options,
            move || Some(started.elapsed()),
            move |event| {
                if let Event::Saved(frame) = event {
                    sink.lock().unwrap().push(frame);
                } else if let Event::Failed(err) = event {
                    panic!("{err}");
                }
            },
        );
        std::thread::sleep(Duration::from_secs(seconds));
        recorder.stop();
        let frames = saved.lock().unwrap();
        assert!(!frames.is_empty());
        for frame in frames.iter() {
            println!(
                "{} {} {}x{} {}",
                frame.at_ms,
                frame.screen,
                frame.width,
                frame.height,
                frame.path.display()
            );
        }
    }
}
