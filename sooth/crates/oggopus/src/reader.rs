use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use opus::{Channels, Decoder};

use crate::SAMPLE_RATE;

const MAX_FRAME: usize = 5760;
const PRE_ROLL: u64 = 3840;

struct Page {
    offset: u64,
    granule: i64,
    continued: bool,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

struct RawPage {
    granule: i64,
    continued: bool,
    lacing: Vec<u8>,
    body: Vec<u8>,
    size: u64,
}

fn read_page<R: Read>(reader: &mut R) -> io::Result<Option<RawPage>> {
    let mut header = [0u8; 27];
    match reader.read_exact(&mut header) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err),
    }
    if &header[0..4] != b"OggS" {
        return Err(invalid("ogg: page sync lost"));
    }
    let granule = i64::from_le_bytes(header[6..14].try_into().expect("8 bytes"));
    let segments = header[26] as usize;
    let mut lacing = vec![0u8; segments];
    reader.read_exact(&mut lacing)?;
    let body_len: usize = lacing.iter().map(|&v| v as usize).sum();
    let mut body = vec![0u8; body_len];
    reader.read_exact(&mut body)?;
    Ok(Some(RawPage {
        granule,
        continued: header[5] & 0x01 != 0,
        lacing,
        body,
        size: (27 + segments + body_len) as u64,
    }))
}

pub struct OpusFileReader {
    file: BufReader<File>,
    channels: usize,
    pre_skip: u64,
    last_granule: u64,
    pages: Vec<Page>,
    next_page: usize,
    decoder: Decoder,
    partial: Vec<u8>,
    drop_partial: bool,
    pending: VecDeque<i16>,
    skip: u64,
    position: i64,
    decoded: Vec<i16>,
}

impl OpusFileReader {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let mut file = BufReader::new(File::open(path)?);
        let mut offset = 0u64;
        let mut packets_seen = 0usize;
        let mut channels = 0usize;
        let mut pre_skip = 0u64;
        let mut header_packet: Vec<u8> = Vec::new();
        let mut pages = Vec::new();
        let mut last_granule = 0u64;
        while let Some(page) = read_page(&mut file)? {
            if packets_seen < 2 {
                let mut cursor = 0;
                for &lace in &page.lacing {
                    header_packet.extend_from_slice(&page.body[cursor..cursor + lace as usize]);
                    cursor += lace as usize;
                    if lace < 255 {
                        if packets_seen == 0 {
                            if header_packet.len() < 19 || &header_packet[0..8] != b"OpusHead" {
                                return Err(invalid("not an Ogg Opus file"));
                            }
                            channels = header_packet[9].max(1) as usize;
                            pre_skip = u16::from_le_bytes([header_packet[10], header_packet[11]]) as u64;
                        }
                        header_packet.clear();
                        packets_seen += 1;
                    }
                }
            } else {
                pages.push(Page {
                    offset,
                    granule: page.granule,
                    continued: page.continued,
                });
                if page.granule >= 0 {
                    last_granule = last_granule.max(page.granule as u64);
                }
            }
            offset += page.size;
        }
        if channels == 0 {
            return Err(invalid("Ogg Opus header missing"));
        }
        let decoder = Self::decoder(channels)?;
        let mut reader = Self {
            file,
            channels: channels.min(2),
            pre_skip,
            last_granule,
            pages,
            next_page: 0,
            decoder,
            partial: Vec::new(),
            drop_partial: false,
            pending: VecDeque::new(),
            skip: pre_skip,
            position: 0,
            decoded: vec![0i16; MAX_FRAME * 2],
        };
        reader.rewind_to(0, 0)?;
        Ok(reader)
    }

    fn decoder(channels: usize) -> io::Result<Decoder> {
        let layout = if channels >= 2 {
            Channels::Stereo
        } else {
            Channels::Mono
        };
        Decoder::new(SAMPLE_RATE, layout).map_err(|e| io::Error::other(e.to_string()))
    }

    fn rewind_to(&mut self, page: usize, skip: u64) -> io::Result<()> {
        self.next_page = page;
        self.partial.clear();
        self.pending.clear();
        self.skip = skip;
        self.drop_partial = self.pages.get(page).is_some_and(|p| p.continued);
        self.decoder = Self::decoder(self.channels)?;
        if let Some(page) = self.pages.get(page) {
            self.file.seek(SeekFrom::Start(page.offset))?;
        }
        Ok(())
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn total_samples(&self) -> i64 {
        self.last_granule.saturating_sub(self.pre_skip) as i64
    }

    pub fn position(&self) -> i64 {
        self.position
    }

    pub fn duration_seconds(&self) -> f64 {
        self.total_samples().max(0) as f64 / SAMPLE_RATE as f64
    }

    fn decode_next_page(&mut self) -> io::Result<bool> {
        if self.next_page >= self.pages.len() {
            return Ok(false);
        }
        let Some(page) = read_page(&mut self.file)? else {
            self.next_page = self.pages.len();
            return Ok(false);
        };
        self.next_page += 1;
        let mut cursor = 0;
        for &lace in &page.lacing {
            let chunk = &page.body[cursor..cursor + lace as usize];
            cursor += lace as usize;
            self.partial.extend_from_slice(chunk);
            if lace == 255 {
                continue;
            }
            let packet = std::mem::take(&mut self.partial);
            if std::mem::take(&mut self.drop_partial) {
                continue;
            }
            let frames = self
                .decoder
                .decode(&packet, &mut self.decoded, false)
                .map_err(|e| io::Error::other(e.to_string()))?;
            let samples = &self.decoded[..frames * self.channels];
            let mut start = 0;
            if self.skip > 0 {
                let skipped = (self.skip as usize).min(frames);
                self.skip -= skipped as u64;
                start = skipped * self.channels;
            }
            self.pending.extend(&samples[start..]);
        }
        Ok(true)
    }

    pub fn read_native(&mut self, buf: &mut [i16]) -> io::Result<usize> {
        let remaining = (self.total_samples() - self.position).max(0) as usize;
        let wanted = (buf.len() / self.channels).min(remaining);
        if wanted == 0 {
            return Ok(0);
        }
        while self.pending.len() < wanted * self.channels {
            if !self.decode_next_page()? {
                break;
            }
        }
        let frames = (self.pending.len() / self.channels).min(wanted);
        for slot in buf.iter_mut().take(frames * self.channels) {
            *slot = self.pending.pop_front().unwrap_or(0);
        }
        self.position += frames as i64;
        Ok(frames)
    }

    pub fn read_stereo(&mut self, buf: &mut [i16]) -> io::Result<usize> {
        if self.channels == 2 {
            return self.read_native(buf);
        }
        let mut mono = vec![0i16; buf.len() / 2];
        let frames = self.read_native(&mut mono)?;
        for (i, sample) in mono[..frames].iter().enumerate() {
            buf[i * 2] = *sample;
            buf[i * 2 + 1] = *sample;
        }
        Ok(frames)
    }

    pub fn seek(&mut self, sample: i64) -> io::Result<()> {
        let sample = sample.clamp(0, self.total_samples().max(0)) as u64;
        let target = sample + self.pre_skip;
        let start_page = self
            .pages
            .iter()
            .rposition(|p| p.granule >= 0 && (p.granule as u64) + PRE_ROLL <= target)
            .map(|i| i + 1)
            .unwrap_or(0);
        let start_granule = if start_page == 0 {
            0
        } else {
            self.pages[start_page - 1].granule.max(0) as u64
        };
        self.rewind_to(start_page, target - start_granule)?;
        self.position = sample as i64;
        Ok(())
    }
}
