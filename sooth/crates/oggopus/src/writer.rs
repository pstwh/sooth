use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use opus::{Application, Bitrate, Channels, Encoder};

use crate::SAMPLE_RATE;
use crate::muxer::{PageWriter, opus_head, opus_tags};

const FRAME_SAMPLES: usize = 960;
const PRE_SKIP: u16 = 312;

pub struct OggOpusWriter {
    path: PathBuf,
    pages: PageWriter<BufWriter<File>>,
    encoder: Encoder,
    channels: usize,
    pending: Vec<i16>,
    packet: Vec<u8>,
    granule: u64,
}

fn opus_err(err: opus::Error) -> io::Error {
    io::Error::other(err.to_string())
}

impl OggOpusWriter {
    pub fn create(path: impl AsRef<Path>, channels: usize, bitrate: i32) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = File::create(&path)?;
        let opus_channels = if channels == 2 {
            Channels::Stereo
        } else {
            Channels::Mono
        };
        let mut encoder = Encoder::new(SAMPLE_RATE, opus_channels, Application::Audio).map_err(opus_err)?;
        if bitrate > 0 {
            encoder.set_bitrate(Bitrate::Bits(bitrate)).map_err(opus_err)?;
        }
        let mut pages = PageWriter::new(BufWriter::with_capacity(64 * 1024, file), 0x6b62_6e02);
        pages.add_packet(opus_head(channels as u8, PRE_SKIP, SAMPLE_RATE));
        pages.flush_page(0, true, false)?;
        pages.add_packet(opus_tags("sooth"));
        pages.flush_page(0, false, false)?;
        Ok(Self {
            path,
            pages,
            encoder,
            channels,
            pending: Vec::with_capacity(FRAME_SAMPLES * channels * 4),
            packet: vec![0u8; 4000],
            granule: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_interleaved(&mut self, samples: &[i16]) -> io::Result<()> {
        self.pending.extend_from_slice(samples);
        let frame_len = FRAME_SAMPLES * self.channels;
        let mut offset = 0;
        while self.pending.len() - offset >= frame_len {
            let frame: Vec<i16> = self.pending[offset..offset + frame_len].to_vec();
            self.encode_frame(&frame)?;
            offset += frame_len;
        }
        self.pending.drain(..offset);
        Ok(())
    }

    fn encode_frame(&mut self, frame: &[i16]) -> io::Result<()> {
        let size = self.encoder.encode(frame, &mut self.packet).map_err(opus_err)?;
        self.pages.add_packet(self.packet[..size].to_vec());
        self.granule += FRAME_SAMPLES as u64;
        if self.pages.full_enough() {
            self.pages.flush_page(PRE_SKIP as u64 + self.granule, false, false)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<PathBuf> {
        let mut real_samples = self.granule;
        if !self.pending.is_empty() {
            real_samples += (self.pending.len() / self.channels) as u64;
            let mut padded = vec![0i16; FRAME_SAMPLES * self.channels];
            padded[..self.pending.len()].copy_from_slice(&self.pending);
            self.pending.clear();
            self.encode_frame(&padded)?;
        }
        self.pages.flush_page(PRE_SKIP as u64 + real_samples, false, true)?;
        let mut out = self.pages.into_inner();
        out.flush()?;
        Ok(self.path)
    }
}
