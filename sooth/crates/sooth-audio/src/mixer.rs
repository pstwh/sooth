use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use oggopus::OggOpusWriter;

use crate::MixMode;

const NORM_TARGET: f64 = 16000.0;
const NORM_FLOOR: f64 = 400.0;
const NORM_MAX_GAIN: f64 = 12.0;
const NORM_MIN_GAIN: f64 = 0.5;
const ENVELOPE_DECAY: f64 = 0.998;
const GAIN_UP_STEP: f64 = 1.008;
const GAIN_DOWN: f64 = 0.85;
const UNPAIRED_LIMIT: usize = 48_000 / 10;

struct Normalizer {
    envelope: f64,
    gain: f64,
}

impl Normalizer {
    fn new() -> Self {
        Self {
            envelope: 0.0,
            gain: 1.0,
        }
    }

    fn process(&mut self, chunk: &mut [i16]) {
        let peak = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f64;
        if peak > self.envelope {
            self.envelope = peak;
        } else {
            self.envelope *= ENVELOPE_DECAY;
        }
        if self.envelope > NORM_FLOOR {
            let target = (NORM_TARGET / self.envelope).clamp(NORM_MIN_GAIN, NORM_MAX_GAIN);
            if target < self.gain {
                self.gain = (self.gain * GAIN_DOWN).max(target);
            } else {
                self.gain = (self.gain * GAIN_UP_STEP).min(target);
            }
        }
        if (self.gain - 1.0).abs() < 0.001 {
            return;
        }
        for sample in chunk.iter_mut() {
            *sample = (*sample as f64 * self.gain).clamp(-32768.0, 32767.0) as i16;
        }
    }
}

fn take(buffer: &mut Vec<i16>, n: usize) -> Vec<i16> {
    let available = n.min(buffer.len());
    let mut chunk: Vec<i16> = buffer.drain(..available).collect();
    chunk.resize(n, 0);
    chunk
}

fn mix(mic: &[i16], sys: &[i16], mode: MixMode) -> Vec<i16> {
    match mode {
        MixMode::StereoSplit => mic.iter().zip(sys).flat_map(|(&m, &s)| [m, s]).collect(),
        MixMode::MonoSum => mic
            .iter()
            .zip(sys)
            .map(|(&m, &s)| (m as i32 + s as i32).clamp(-32768, 32767) as i16)
            .collect(),
    }
}

pub fn run_mono(mic: Receiver<Vec<i16>>, mut writer: OggOpusWriter) -> std::io::Result<PathBuf> {
    for chunk in mic {
        writer.write_interleaved(&chunk)?;
    }
    writer.finish()
}

pub fn run_mixed(
    mic: Receiver<Vec<i16>>,
    sys: Receiver<Vec<i16>>,
    mode: MixMode,
    mut writer: OggOpusWriter,
) -> std::io::Result<PathBuf> {
    let mut mic_buf: Vec<i16> = Vec::new();
    let mut sys_buf: Vec<i16> = Vec::new();
    let mut mic_open = true;
    let mut sys_open = true;
    let mut mic_norm = Normalizer::new();
    let mut sys_norm = Normalizer::new();
    loop {
        if mic_open {
            match mic.recv_timeout(Duration::from_millis(20)) {
                Ok(chunk) => mic_buf.extend(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => mic_open = false,
            }
            loop {
                match mic.try_recv() {
                    Ok(chunk) => mic_buf.extend(chunk),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        mic_open = false;
                        break;
                    }
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
        while sys_open {
            match sys.try_recv() {
                Ok(chunk) => sys_buf.extend(chunk),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => sys_open = false,
            }
        }
        let finished = !mic_open && !sys_open;
        let mut n = mic_buf.len().min(sys_buf.len());
        let larger = mic_buf.len().max(sys_buf.len());
        if n == 0 && (larger > UNPAIRED_LIMIT || finished) {
            n = larger;
        }
        if finished {
            n = larger;
        }
        if n > 0 {
            let mut mic_chunk = take(&mut mic_buf, n);
            let mut sys_chunk = take(&mut sys_buf, n);
            mic_norm.process(&mut mic_chunk);
            sys_norm.process(&mut sys_chunk);
            writer.write_interleaved(&mix(&mic_chunk, &sys_chunk, mode))?;
        }
        if finished {
            break;
        }
    }
    writer.finish()
}
