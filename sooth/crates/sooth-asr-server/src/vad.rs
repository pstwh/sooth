use crate::decode::TARGET_RATE;

const FRAME_LEN: usize = TARGET_RATE as usize / 50;
const MAX_SEGMENT_S: f64 = 28.0;
const MIN_SPLIT_S: f64 = 18.0;
const SILENCE_RATIO: f64 = 0.15;

pub struct Segment<'a> {
    pub samples: &'a [f32],
    pub start_s: f64,
    pub end_s: f64,
}

fn secs(n: usize) -> f64 {
    n as f64 / TARGET_RATE as f64
}

pub fn split_segments(samples: &[f32]) -> Vec<Segment<'_>> {
    let max_samples = (MAX_SEGMENT_S * TARGET_RATE as f64) as usize;
    let min_split = (MIN_SPLIT_S * TARGET_RATE as f64) as usize;
    if samples.is_empty() {
        return Vec::new();
    }
    if samples.len() <= max_samples {
        return vec![Segment {
            samples,
            start_s: 0.0,
            end_s: secs(samples.len()),
        }];
    }
    let energies: Vec<f64> = samples
        .as_chunks::<FRAME_LEN>()
        .0
        .iter()
        .map(|frame| (frame.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / FRAME_LEN as f64).sqrt())
        .collect();
    let global = if energies.is_empty() {
        0.0
    } else {
        (energies.iter().map(|e| e * e).sum::<f64>() / energies.len() as f64).sqrt()
    };
    let threshold = global * SILENCE_RATIO;

    let mut segments = Vec::new();
    let mut start = 0;
    while samples.len() - start > max_samples {
        let split = quietest_split(&energies, start + min_split, start + max_samples, threshold).max(start + 1);
        segments.push(Segment {
            samples: &samples[start..split],
            start_s: secs(start),
            end_s: secs(split),
        });
        start = split;
    }
    if start < samples.len() {
        segments.push(Segment {
            samples: &samples[start..],
            start_s: secs(start),
            end_s: secs(samples.len()),
        });
    }
    segments
}

fn quietest_split(energies: &[f64], from: usize, to: usize, threshold: f64) -> usize {
    let from_frame = from / FRAME_LEN;
    let to_frame = (to / FRAME_LEN).min(energies.len());
    if from_frame >= to_frame {
        return to;
    }
    let mut last_silent = None;
    let mut quietest = from_frame;
    for (i, &energy) in energies.iter().enumerate().take(to_frame).skip(from_frame) {
        if energy < energies[quietest] {
            quietest = i;
        }
        if energy <= threshold {
            last_silent = Some(i);
        }
    }
    last_silent.unwrap_or(quietest) * FRAME_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_audio_at_silence() {
        let rate = TARGET_RATE as usize;
        let mut samples = vec![0.5f32; rate * 20];
        samples.extend(vec![0.0f32; rate]);
        samples.extend(vec![0.5f32; rate * 20]);
        let segments = split_segments(&samples);
        assert_eq!(segments.len(), 2);
        assert!((segments[0].end_s - 21.0).abs() < 1.0, "split at {}", segments[0].end_s);
        assert_eq!(segments.iter().map(|s| s.samples.len()).sum::<usize>(), samples.len());
    }
}
