use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use oggopus::OpusFileReader;

use crate::resample::Resampler;

const SOURCE_RATE: i64 = 48_000;
const BUFFER_SECONDS: f32 = 0.4;

enum Command {
    Play,
    Pause,
    Seek(f64),
    Quit,
}

struct Shared {
    position: AtomicI64,
    playing: AtomicBool,
    failed: AtomicBool,
    consumed: AtomicI64,
    queue: Mutex<VecDeque<f32>>,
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
            failed: AtomicBool::new(false),
            consumed: AtomicI64::new(0),
            queue: Mutex::new(VecDeque::new()),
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
            .store((seconds.max(0.0) * SOURCE_RATE as f64) as i64, Ordering::Relaxed);
        let _ = self.commands.send(Command::Seek(seconds));
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }

    pub fn position(&self) -> f64 {
        self.shared.position.load(Ordering::Relaxed).max(0) as f64 / SOURCE_RATE as f64
    }

    pub fn duration(&self) -> f64 {
        self.total_samples as f64 / SOURCE_RATE as f64
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    device
        .build_output_stream::<T, _, _>(
            config,
            move |out: &mut [T], _| {
                let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                let playing = shared.playing.load(Ordering::Relaxed);
                let mut frames = 0;
                for frame in out.chunks_mut(channels) {
                    let (left, right) = if playing && queue.len() >= 2 {
                        frames += 1;
                        (queue.pop_front().unwrap_or(0.0), queue.pop_front().unwrap_or(0.0))
                    } else {
                        (0.0, 0.0)
                    };
                    for (c, slot) in frame.iter_mut().enumerate() {
                        let value = match (channels, c) {
                            (1, _) => (left + right) / 2.0,
                            (_, 0) => left,
                            (_, 1) => right,
                            _ => 0.0,
                        };
                        *slot = T::from_sample(value);
                    }
                }
                shared.consumed.fetch_add(frames, Ordering::Relaxed);
            },
            |err| eprintln!("playback error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}

fn open_output(shared: Arc<Shared>) -> Option<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let rate = supported.sample_rate();
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, shared),
        SampleFormat::I16 => build::<i16>(&device, config, shared),
        SampleFormat::I32 => build::<i32>(&device, config, shared),
        SampleFormat::U16 => build::<u16>(&device, config, shared),
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some((stream, rate))
}

fn playback_loop(mut reader: OpusFileReader, commands: Receiver<Command>, shared: Arc<Shared>) {
    let mut output: Option<(cpal::Stream, u32)> = None;
    let mut left = Resampler::new(SOURCE_RATE as u32, SOURCE_RATE as u32);
    let mut right = Resampler::new(SOURCE_RATE as u32, SOURCE_RATE as u32);
    let mut buffer = vec![0i16; 960 * 2];
    let mut base = 0i64;
    loop {
        let playing = shared.playing.load(Ordering::Relaxed);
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
        let device_rate = output.as_ref().map(|(_, rate)| *rate).unwrap_or(SOURCE_RATE as u32);
        match command {
            Some(Command::Quit) => break,
            Some(Command::Play) => {
                if output.is_none() {
                    output = open_output(shared.clone());
                    if let Some((_, rate)) = &output {
                        left = Resampler::new(SOURCE_RATE as u32, *rate);
                        right = Resampler::new(SOURCE_RATE as u32, *rate);
                    }
                }
                if output.is_none() {
                    shared.failed.store(true, Ordering::Relaxed);
                    continue;
                }
                shared.playing.store(true, Ordering::Relaxed);
            }
            Some(Command::Pause) => shared.playing.store(false, Ordering::Relaxed),
            Some(Command::Seek(seconds)) => {
                let _ = reader.seek((seconds * SOURCE_RATE as f64) as i64);
                shared.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
                shared.consumed.store(0, Ordering::Relaxed);
                base = reader.position();
            }
            None => {}
        }
        let consumed = shared.consumed.load(Ordering::Relaxed);
        shared
            .position
            .store(base + consumed * SOURCE_RATE / device_rate as i64, Ordering::Relaxed);
        if !shared.playing.load(Ordering::Relaxed) {
            continue;
        }
        let queued = shared.queue.lock().unwrap_or_else(|e| e.into_inner()).len();
        if queued as f32 > device_rate as f32 * 2.0 * BUFFER_SECONDS {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let frames = reader.read_stereo(&mut buffer).unwrap_or(0);
        if frames == 0 {
            let empty = shared.queue.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
            if empty {
                shared.playing.store(false, Ordering::Relaxed);
                let _ = reader.seek(0);
                base = 0;
                shared.consumed.store(0, Ordering::Relaxed);
                shared.position.store(0, Ordering::Relaxed);
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
            continue;
        }
        let l: Vec<f32> = buffer[..frames * 2]
            .iter()
            .step_by(2)
            .map(|&s| s as f32 / 32768.0)
            .collect();
        let r: Vec<f32> = buffer[..frames * 2]
            .iter()
            .skip(1)
            .step_by(2)
            .map(|&s| s as f32 / 32768.0)
            .collect();
        let (mut lo, mut ro) = (Vec::new(), Vec::new());
        left.process(&l, &mut lo);
        right.process(&r, &mut ro);
        let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        for (a, b) in lo.into_iter().zip(ro) {
            queue.push_back(a);
            queue.push_back(b);
        }
    }
}
