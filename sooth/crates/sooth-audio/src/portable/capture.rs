use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

use crate::devices::LOOPBACK_PREFIX;
use crate::i18n::{t, tf};
use crate::resample::{Resampler, to_i16};

pub const CAPTURE_RATE: u32 = 48_000;

pub struct Capture {
    pub receiver: Receiver<Vec<i16>>,
    pub thread: JoinHandle<()>,
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut sink: impl FnMut(&[f32]) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut scratch: Vec<f32> = Vec::new();
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                scratch.clear();
                scratch.extend(data.iter().map(|s| f32::from_sample(*s)));
                sink(&scratch);
            },
            |err| eprintln!("capture error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}

pub fn start(
    source: &str,
    stream_name: &str,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
) -> Result<Capture, String> {
    let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
    let (tx, rx): (SyncSender<Vec<i16>>, Receiver<Vec<i16>>) = sync_channel(1024);
    let loopback = source.starts_with(LOOPBACK_PREFIX);
    let thread = std::thread::Builder::new()
        .name(format!("capture-{stream_name}"))
        .spawn(move || {
            let host = cpal::default_host();
            let device = if loopback {
                host.default_output_device()
            } else {
                host.default_input_device()
            };
            let Some(device) = device else {
                let _ = ready_tx.send(Err(t("audio.device_not_found").into()));
                return;
            };
            let supported = if loopback {
                device.default_output_config()
            } else {
                device.default_input_config()
            };
            let supported = match supported {
                Ok(config) => config,
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return;
                }
            };
            let channels = supported.channels().max(1) as usize;
            let mut resampler = Resampler::new(supported.sample_rate(), CAPTURE_RATE);
            let mut mono: Vec<f32> = Vec::new();
            let mut resampled: Vec<f32> = Vec::new();
            let sink_level = level.clone();
            let sink_paused = paused.clone();
            let sink = move |data: &[f32]| {
                mono.clear();
                mono.extend(
                    data.chunks(channels)
                        .map(|frame| frame.iter().sum::<f32>() / channels as f32),
                );
                resampled.clear();
                resampler.process(&mono, &mut resampled);
                if sink_paused.load(Ordering::Relaxed) {
                    sink_level.store(0f32.to_bits(), Ordering::Relaxed);
                    return;
                }
                let peak = resampled.iter().fold(0f32, |acc, s| acc.max(s.abs()));
                sink_level.store(peak.to_bits(), Ordering::Relaxed);
                let samples: Vec<i16> = resampled.iter().map(|&s| to_i16(s)).collect();
                if let Err(TrySendError::Disconnected(_)) = tx.try_send(samples) {}
            };
            let config = supported.config();
            let stream = match supported.sample_format() {
                SampleFormat::F32 => build::<f32>(&device, config, sink),
                SampleFormat::I16 => build::<i16>(&device, config, sink),
                SampleFormat::I32 => build::<i32>(&device, config, sink),
                SampleFormat::U16 => build::<u16>(&device, config, sink),
                other => Err(tf("audio.unsupported_format", &[("format", &other)])),
            };
            let stream = match stream.and_then(|s| s.play().map(|_| s).map_err(|e| e.to_string())) {
                Ok(stream) => stream,
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(40));
            }
            drop(stream);
            level.store(0f32.to_bits(), Ordering::Relaxed);
        })
        .map_err(|e| e.to_string())?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Capture { receiver: rx, thread }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => Err("capture thread failed".into()),
    }
}
