use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;

pub const CAPTURE_RATE: u32 = 48_000;
const CHUNK_SAMPLES: usize = 480;

pub struct Capture {
    pub receiver: Receiver<Vec<i16>>,
    pub thread: JoinHandle<()>,
}

pub fn start(
    source: &str,
    stream_name: &str,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
) -> Result<Capture, String> {
    let spec = Spec {
        format: Format::S16NE,
        channels: 1,
        rate: CAPTURE_RATE,
    };
    let attr = BufferAttr {
        maxlength: u32::MAX,
        tlength: u32::MAX,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: (CHUNK_SAMPLES * 2 * 2) as u32,
    };
    let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
    let (tx, rx): (SyncSender<Vec<i16>>, Receiver<Vec<i16>>) = sync_channel(1024);
    let source = source.to_string();
    let stream_name = stream_name.to_string();
    let thread = std::thread::Builder::new()
        .name(format!("capture-{stream_name}"))
        .spawn(move || {
            let simple = match Simple::new(
                None,
                "sooth",
                Direction::Record,
                Some(&source),
                &stream_name,
                &spec,
                None,
                Some(&attr),
            ) {
                Ok(simple) => {
                    let _ = ready_tx.send(Ok(()));
                    simple
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("{source}: {err}")));
                    return;
                }
            };
            let mut bytes = vec![0u8; CHUNK_SAMPLES * 2];
            while !stop.load(Ordering::Relaxed) {
                if simple.read(&mut bytes).is_err() {
                    break;
                }
                let samples: Vec<i16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_ne_bytes(*b))
                    .collect();
                let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
                if paused.load(Ordering::Relaxed) {
                    level.store(0f32.to_bits(), Ordering::Relaxed);
                    continue;
                }
                level.store(peak.to_bits(), Ordering::Relaxed);
                match tx.try_send(samples) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => break,
                }
            }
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
