use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;
use oggopus::OpusFileReader;

use crate::i18n::t;

const PLAYBACK_RATE: u32 = 48_000;
const CHUNK_FRAMES: usize = 960;

enum Command {
    Play,
    Pause,
    Seek(f64),
    Quit,
}

struct Shared {
    position: AtomicI64,
    playing: AtomicBool,
    finished: AtomicBool,
    failed: AtomicBool,
}

pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    total_samples: i64,
}

impl Player {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let reader = OpusFileReader::open(path)?;
        let total_samples = reader.total_samples().max(0);
        let shared = Arc::new(Shared {
            position: AtomicI64::new(0),
            playing: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        let (tx, rx) = channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("player".into())
            .spawn(move || playback_loop(reader, rx, thread_shared))?;
        Ok(Self {
            commands: tx,
            shared,
            total_samples,
        })
    }

    pub fn play(&self) {
        self.shared.finished.store(false, Ordering::Relaxed);
        let _ = self.commands.send(Command::Play);
    }

    pub fn pause(&self) {
        let _ = self.commands.send(Command::Pause);
    }

    pub fn toggle(&self) {
        if self.is_playing() { self.pause() } else { self.play() }
    }

    pub fn seek(&self, seconds: f64) {
        self.shared
            .position
            .store((seconds.max(0.0) * PLAYBACK_RATE as f64) as i64, Ordering::Relaxed);
        let _ = self.commands.send(Command::Seek(seconds));
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }

    pub fn position(&self) -> f64 {
        self.shared.position.load(Ordering::Relaxed).max(0) as f64 / PLAYBACK_RATE as f64
    }

    pub fn duration(&self) -> f64 {
        self.total_samples as f64 / PLAYBACK_RATE as f64
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
    }
}

fn open_output() -> Option<Simple> {
    let spec = Spec {
        format: Format::S16NE,
        channels: 2,
        rate: PLAYBACK_RATE,
    };
    let attr = BufferAttr {
        maxlength: u32::MAX,
        tlength: (PLAYBACK_RATE as usize / 10 * 4) as u32,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: u32::MAX,
    };
    Simple::new(
        None,
        "sooth",
        Direction::Playback,
        None,
        t("audio.stream_playback"),
        &spec,
        None,
        Some(&attr),
    )
    .ok()
}

fn playback_loop(mut reader: OpusFileReader, commands: Receiver<Command>, shared: Arc<Shared>) {
    let mut output: Option<Simple> = None;
    let mut playing = false;
    let mut buffer = vec![0i16; CHUNK_FRAMES * 2];
    let mut bytes = vec![0u8; CHUNK_FRAMES * 4];
    loop {
        let command = if playing {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };
        match command {
            Some(Command::Quit) => break,
            Some(Command::Play) => {
                if output.is_none() {
                    output = open_output();
                }
                if output.is_none() {
                    shared.failed.store(true, Ordering::Relaxed);
                    continue;
                }
                playing = true;
            }
            Some(Command::Pause) => {
                playing = false;
                if let Some(out) = output.as_ref() {
                    let _ = out.flush();
                }
                shared.position.store(reader.position(), Ordering::Relaxed);
            }
            Some(Command::Seek(seconds)) => {
                if let Some(out) = output.as_ref() {
                    let _ = out.flush();
                }
                let _ = reader.seek((seconds * PLAYBACK_RATE as f64) as i64);
                shared.position.store(reader.position(), Ordering::Relaxed);
            }
            None => {}
        }
        shared.playing.store(playing, Ordering::Relaxed);
        if !playing {
            continue;
        }
        let frames = reader.read_stereo(&mut buffer).unwrap_or(0);
        if frames == 0 {
            if let Some(out) = output.as_ref() {
                let _ = out.drain();
            }
            playing = false;
            let _ = reader.seek(0);
            shared.position.store(0, Ordering::Relaxed);
            shared.playing.store(false, Ordering::Relaxed);
            shared.finished.store(true, Ordering::Relaxed);
            continue;
        }
        for (i, sample) in buffer[..frames * 2].iter().enumerate() {
            bytes[i * 2..i * 2 + 2].copy_from_slice(&sample.to_ne_bytes());
        }
        let Some(out) = output.as_ref() else { continue };
        if out.write(&bytes[..frames * 4]).is_err() {
            shared.failed.store(true, Ordering::Relaxed);
            playing = false;
            continue;
        }
        let latency = out
            .get_latency()
            .map(|l| (l.0 as i64 * PLAYBACK_RATE as i64) / 1_000_000)
            .unwrap_or(0);
        shared
            .position
            .store((reader.position() - latency).max(0), Ordering::Relaxed);
    }
}
