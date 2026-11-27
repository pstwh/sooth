mod muxer;
mod peaks;
mod reader;
mod writer;

pub use peaks::{PEAK_BUCKETS, load_or_compute_peaks, load_or_compute_peaks_at, peaks_cache_path};
pub use reader::OpusFileReader;
pub use writer::OggOpusWriter;

pub const SAMPLE_RATE: u32 = 48_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_reads_and_seeks() {
        let path = std::env::temp_dir().join(format!("oggopus-test-{}.ogg", std::process::id()));
        let mut writer = OggOpusWriter::create(&path, 2, 48_000).expect("writer");
        let seconds = 3;
        let samples: Vec<i16> = (0..SAMPLE_RATE as usize * seconds)
            .flat_map(|i| {
                let v = ((i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 8000.0) as i16;
                [v, -v]
            })
            .collect();
        writer.write_interleaved(&samples).expect("write");
        writer.finish().expect("finish");

        let mut reader = OpusFileReader::open(&path).expect("open");
        assert_eq!(reader.channels(), 2);
        assert_eq!(reader.total_samples(), (SAMPLE_RATE as usize * seconds) as i64);
        let mut buf = vec![0i16; 4096];
        let mut total = 0;
        loop {
            let frames = reader.read_stereo(&mut buf).expect("read");
            if frames == 0 {
                break;
            }
            total += frames;
        }
        assert_eq!(total, SAMPLE_RATE as usize * seconds);
        reader.seek(SAMPLE_RATE as i64).expect("seek");
        assert_eq!(reader.position(), SAMPLE_RATE as i64);
        let frames = reader.read_stereo(&mut buf).expect("read after seek");
        assert!(frames > 0);
        let energy: i64 = buf[..frames * 2].iter().map(|&s| (s as i64).abs()).sum();
        assert!(energy > 0);
        let peaks = load_or_compute_peaks(&path).expect("peaks");
        assert_eq!(peaks.len(), PEAK_BUCKETS);
        let _ = std::fs::remove_file(peaks_cache_path(&path));
        let _ = std::fs::remove_file(&path);
    }
}
