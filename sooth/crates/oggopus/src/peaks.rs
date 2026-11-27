use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::OpusFileReader;

pub const PEAK_BUCKETS: usize = 600;

pub fn peaks_cache_path(audio: &Path) -> PathBuf {
    let mut name = audio.as_os_str().to_os_string();
    name.push(".peaks.json");
    PathBuf::from(name)
}

fn load_cached(audio: &Path) -> Option<Vec<f32>> {
    let data = fs::read(peaks_cache_path(audio)).ok()?;
    let peaks: Vec<f32> = serde_json::from_slice(&data).ok()?;
    (peaks.len() == PEAK_BUCKETS).then_some(peaks)
}

fn compute(audio: &Path) -> io::Result<Vec<f32>> {
    let mut reader = OpusFileReader::open(audio)?;
    let total = reader.total_samples().max(1);
    let per_bucket = total / PEAK_BUCKETS as i64 + 1;
    let mut peaks = vec![0f32; PEAK_BUCKETS];
    let mut buf = vec![0i16; 4800 * 2];
    let mut position: i64 = 0;
    loop {
        let frames = reader.read_stereo(&mut buf)?;
        if frames == 0 {
            break;
        }
        for i in 0..frames {
            let peak = buf[i * 2].unsigned_abs().max(buf[i * 2 + 1].unsigned_abs());
            let bucket = (((position + i as i64) / per_bucket) as usize).min(PEAK_BUCKETS - 1);
            let value = peak as f32 / 32768.0;
            if value > peaks[bucket] {
                peaks[bucket] = value;
            }
        }
        position += frames as i64;
    }
    Ok(peaks)
}

pub fn load_or_compute_peaks(audio: &Path) -> io::Result<Vec<f32>> {
    if let Some(cached) = load_cached(audio) {
        return Ok(cached);
    }
    let peaks = compute(audio)?;
    if let Ok(json) = serde_json::to_vec(&peaks) {
        let _ = fs::write(peaks_cache_path(audio), json);
    }
    Ok(peaks)
}

pub fn load_or_compute_peaks_at(audio: &Path, cache: &Path) -> io::Result<Vec<f32>> {
    if let Ok(data) = fs::read(cache)
        && let Ok(peaks) = serde_json::from_slice::<Vec<f32>>(&data)
        && peaks.len() == PEAK_BUCKETS
    {
        return Ok(peaks);
    }
    let peaks = compute(audio)?;
    if let Some(parent) = cache.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec(&peaks) {
        let _ = fs::write(cache, json);
    }
    Ok(peaks)
}
