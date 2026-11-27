use std::io::Write;
use std::process::{Command, Stdio};

use oggopus::OpusFileReader;

pub const TARGET_RATE: u32 = 16_000;

struct TempFile(std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_file(data: &[u8], extension: &str) -> std::io::Result<TempFile> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("rs-asr-{}-{nanos}.{extension}", std::process::id()));
    std::fs::write(&path, data)?;
    Ok(TempFile(path))
}

fn extension(filename: Option<&str>) -> String {
    filename
        .and_then(|f| f.rsplit_once('.').map(|(_, e)| e.to_lowercase()))
        .filter(|e| !e.is_empty() && e.len() <= 5)
        .unwrap_or_else(|| "bin".into())
}

pub fn decode_to_mono_16k(data: &[u8], filename: Option<&str>) -> Result<Vec<f32>, String> {
    let ext = extension(filename);
    if data.starts_with(b"OggS")
        && let Ok(samples) = decode_opus(data)
    {
        return Ok(samples);
    }
    if data.starts_with(b"RIFF")
        && let Ok((samples, rate)) = decode_wav(data)
    {
        return Ok(resample_to_16k(&samples, rate));
    }
    decode_ffmpeg(data, &ext)
}

fn decode_opus(data: &[u8]) -> Result<Vec<f32>, String> {
    let file = temp_file(data, "ogg").map_err(|e| e.to_string())?;
    let mut reader = OpusFileReader::open(&file.0).map_err(|e| e.to_string())?;
    let channels = reader.channels();
    let mut buf = vec![0i16; 5760 * channels.max(2)];
    let mut mono = Vec::with_capacity(reader.total_samples().max(0) as usize);
    loop {
        let frames = reader.read_native(&mut buf).map_err(|e| e.to_string())?;
        if frames == 0 {
            break;
        }
        for frame in buf[..frames * channels].chunks_exact(channels) {
            let sum: f32 = frame.iter().map(|&s| s as f32).sum();
            mono.push(sum / channels as f32 / 32768.0);
        }
    }
    Ok(resample_to_16k(&mono, oggopus::SAMPLE_RATE))
}

fn decode_wav(data: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a wav file".into());
    }
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut audio: &[u8] = &[];
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let mut size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
        let body = pos + 8;
        size = size.min(data.len() - body);
        match id {
            b"fmt " if size >= 16 => {
                channels = u16::from_le_bytes([data[body + 2], data[body + 3]]);
                rate = u32::from_le_bytes([data[body + 4], data[body + 5], data[body + 6], data[body + 7]]);
                bits = u16::from_le_bytes([data[body + 14], data[body + 15]]);
            }
            b"data" => audio = &data[body..body + size],
            _ => {}
        }
        pos = body + size + (size % 2);
    }
    if rate == 0 || channels == 0 || bits != 16 || audio.is_empty() {
        return Err("unsupported wav format (need 16-bit PCM)".into());
    }
    let ch = channels as usize;
    let mono = audio
        .chunks_exact(2 * ch)
        .map(|frame| {
            let sum: f32 = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b) as f32)
                .sum();
            sum / ch as f32 / 32768.0
        })
        .collect();
    Ok((mono, rate))
}

fn decode_ffmpeg(data: &[u8], ext: &str) -> Result<Vec<f32>, String> {
    let file = temp_file(data, ext).map_err(|e| e.to_string())?;
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&file.0)
        .args(["-f", "s16le", "-ac", "1", "-ar", &TARGET_RATE.to_string(), "-"])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "unsupported format and ffmpeg not found".to_string())?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg decode failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
        .collect())
}

pub fn resample_to_16k(samples: &[f32], rate: u32) -> Vec<f32> {
    if rate == TARGET_RATE {
        return samples.to_vec();
    }
    if rate == 48_000 {
        return samples
            .chunks(3)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect();
    }
    let ratio = rate as f64 / TARGET_RATE as f64;
    let len = (samples.len() as f64 / ratio) as usize;
    (0..len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let j = pos as usize;
            let frac = (pos - j as f64) as f32;
            match (samples.get(j), samples.get(j + 1)) {
                (Some(&a), Some(&b)) => a * (1.0 - frac) + b * frac,
                (Some(&a), None) => a,
                _ => 0.0,
            }
        })
        .collect()
}

pub fn encode_wav_16k_mono(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_len as usize);
    buf.write_all(b"RIFF").ok();
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&TARGET_RATE.to_le_bytes());
    buf.extend_from_slice(&(TARGET_RATE * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        let v = (s * 32767.0).clamp(-32768.0, 32767.0) as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf
}
