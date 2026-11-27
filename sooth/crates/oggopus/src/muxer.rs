use std::io::{self, Write};

const CRC_TABLE: [u32; 256] = build_crc_table();

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            r = if r & 0x8000_0000 != 0 {
                (r << 1) ^ 0x04c1_1db7
            } else {
                r << 1
            };
            bit += 1;
        }
        table[i] = r;
        i += 1;
    }
    table
}

fn ogg_crc(data: &[u8]) -> u32 {
    data.iter()
        .fold(0u32, |crc, &b| (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ b) as usize])
}

pub struct PageWriter<W: Write> {
    out: W,
    serial: u32,
    sequence: u32,
    packets: Vec<Vec<u8>>,
    segments: usize,
}

impl<W: Write> PageWriter<W> {
    pub fn new(out: W, serial: u32) -> Self {
        Self {
            out,
            serial,
            sequence: 0,
            packets: Vec::new(),
            segments: 0,
        }
    }

    pub fn add_packet(&mut self, packet: Vec<u8>) {
        self.segments += packet.len() / 255 + 1;
        self.packets.push(packet);
    }

    pub fn full_enough(&self) -> bool {
        self.segments >= 200
    }

    pub fn flush_page(&mut self, granule: u64, bos: bool, eos: bool) -> io::Result<()> {
        if self.packets.is_empty() && !bos && !eos {
            return Ok(());
        }
        let mut lacing = Vec::with_capacity(self.segments);
        let mut body = Vec::new();
        for packet in &self.packets {
            body.extend_from_slice(packet);
            let mut remaining = packet.len();
            while remaining >= 255 {
                lacing.push(255u8);
                remaining -= 255;
            }
            lacing.push(remaining as u8);
        }

        let mut page = Vec::with_capacity(27 + lacing.len() + body.len());
        page.extend_from_slice(b"OggS");
        page.push(0);
        let mut flags = 0u8;
        if bos {
            flags |= 0x02;
        }
        if eos {
            flags |= 0x04;
        }
        page.push(flags);
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&self.serial.to_le_bytes());
        page.extend_from_slice(&self.sequence.to_le_bytes());
        page.extend_from_slice(&[0, 0, 0, 0]);
        page.push(lacing.len() as u8);
        page.extend_from_slice(&lacing);
        page.extend_from_slice(&body);
        let crc = ogg_crc(&page);
        page[22..26].copy_from_slice(&crc.to_le_bytes());

        self.out.write_all(&page)?;
        self.sequence += 1;
        self.packets.clear();
        self.segments = 0;
        Ok(())
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}

pub fn opus_head(channels: u8, pre_skip: u16, input_rate: u32) -> Vec<u8> {
    let mut head = Vec::with_capacity(19);
    head.extend_from_slice(b"OpusHead");
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&input_rate.to_le_bytes());
    head.extend_from_slice(&0u16.to_le_bytes());
    head.push(0);
    head
}

pub fn opus_tags(vendor: &str) -> Vec<u8> {
    let mut tags = Vec::with_capacity(16 + vendor.len());
    tags.extend_from_slice(b"OpusTags");
    tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags.extend_from_slice(vendor.as_bytes());
    tags.extend_from_slice(&0u32.to_le_bytes());
    tags
}
