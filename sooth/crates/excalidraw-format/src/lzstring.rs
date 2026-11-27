use std::collections::HashMap;

const BASE64: &[u8; 65] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";

struct BitWriter {
    bits_per_char: u32,
    value: u32,
    position: u32,
    output: Vec<u8>,
}

impl BitWriter {
    fn push_bit(&mut self, bit: u32) {
        self.value = (self.value << 1) | (bit & 1);
        if self.position == self.bits_per_char - 1 {
            self.position = 0;
            self.output.push(BASE64[self.value as usize]);
            self.value = 0;
        } else {
            self.position += 1;
        }
    }

    fn push_bits(&mut self, count: u32, mut value: u32) {
        for _ in 0..count {
            self.push_bit(value & 1);
            value >>= 1;
        }
    }

    fn push_zero_bits(&mut self, count: u32) {
        for _ in 0..count {
            self.push_bit(0);
        }
    }
}

struct Compressor {
    writer: BitWriter,
    enlarge_in: u32,
    num_bits: u32,
}

impl Compressor {
    fn enlarge(&mut self) {
        self.enlarge_in -= 1;
        if self.enlarge_in == 0 {
            self.enlarge_in = 1 << self.num_bits;
            self.num_bits += 1;
        }
    }

    fn emit(&mut self, code: u32, pending_char: Option<u16>) {
        match pending_char {
            Some(c) => {
                if c < 256 {
                    self.writer.push_zero_bits(self.num_bits);
                    self.writer.push_bits(8, c as u32);
                } else {
                    self.writer.push_bits(self.num_bits, 1);
                    self.writer.push_bits(16, c as u32);
                }
                self.enlarge();
            }
            None => self.writer.push_bits(self.num_bits, code),
        }
        self.enlarge();
    }
}

pub fn compress_to_base64(input: &str) -> String {
    let units: Vec<u16> = input.encode_utf16().collect();
    let mut compressor = Compressor {
        writer: BitWriter {
            bits_per_char: 6,
            value: 0,
            position: 0,
            output: Vec::new(),
        },
        enlarge_in: 2,
        num_bits: 2,
    };
    let mut chars: HashMap<u16, u32> = HashMap::new();
    let mut pairs: HashMap<(u32, u16), u32> = HashMap::new();
    let mut to_create: std::collections::HashSet<u16> = std::collections::HashSet::new();
    let mut dict_size: u32 = 3;
    let mut w: Option<(u32, Option<u16>)> = None;
    for &c in &units {
        if let std::collections::hash_map::Entry::Vacant(entry) = chars.entry(c) {
            entry.insert(dict_size);
            dict_size += 1;
            to_create.insert(c);
        }
        match w {
            None => {
                w = Some((chars[&c], Some(c)));
            }
            Some((w_code, w_single)) => {
                if let Some(&code) = pairs.get(&(w_code, c)) {
                    w = Some((code, None));
                } else {
                    let pending = w_single.filter(|single| to_create.contains(single));
                    if let Some(single) = pending {
                        to_create.remove(&single);
                    }
                    compressor.emit(w_code, pending);
                    pairs.insert((w_code, c), dict_size);
                    dict_size += 1;
                    w = Some((chars[&c], Some(c)));
                }
            }
        }
    }
    if let Some((w_code, w_single)) = w {
        let pending = w_single.filter(|single| to_create.contains(single));
        compressor.emit(w_code, pending);
    }
    compressor.writer.push_bits(compressor.num_bits, 2);
    loop {
        compressor.writer.value <<= 1;
        if compressor.writer.position == compressor.writer.bits_per_char - 1 {
            let value = compressor.writer.value as usize;
            compressor.writer.output.push(BASE64[value]);
            break;
        }
        compressor.writer.position += 1;
    }
    let mut output = compressor.writer.output;
    while !output.len().is_multiple_of(4) {
        output.push(b'=');
    }
    String::from_utf8(output).unwrap_or_default()
}

fn base64_value(byte: u8) -> u32 {
    BASE64.iter().position(|&b| b == byte).unwrap_or(0) as u32
}

struct BitReader<'a> {
    data: &'a [u8],
    value: u32,
    position: u32,
    index: usize,
}

impl BitReader<'_> {
    fn next_value(&self, index: usize) -> u32 {
        self.data.get(index).map(|&b| base64_value(b)).unwrap_or(0)
    }

    fn read(&mut self, count: u32) -> u32 {
        let mut bits = 0;
        let mut power = 1;
        for _ in 0..count {
            let bit = self.value & self.position;
            self.position >>= 1;
            if self.position == 0 {
                self.position = 32;
                self.value = self.next_value(self.index);
                self.index += 1;
            }
            if bit > 0 {
                bits |= power;
            }
            power <<= 1;
        }
        bits
    }
}

pub fn decompress_from_base64(input: &str) -> Option<String> {
    let data: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if data.is_empty() {
        return None;
    }
    let mut reader = BitReader {
        data: &data,
        value: 0,
        position: 32,
        index: 1,
    };
    reader.value = reader.next_value(0);
    let length = data.len();
    let mut dictionary: Vec<Vec<u16>> = vec![vec![0], vec![1], vec![2]];
    let mut enlarge_in: u32 = 4;
    let mut num_bits: u32 = 3;
    let first = match reader.read(2) {
        0 => reader.read(8) as u16,
        1 => reader.read(16) as u16,
        _ => return Some(String::new()),
    };
    dictionary.push(vec![first]);
    let mut w = vec![first];
    let mut result: Vec<u16> = vec![first];
    loop {
        if reader.index > length {
            return Some(String::new());
        }
        let mut code = reader.read(num_bits) as usize;
        match code {
            0 | 1 => {
                let bits = if code == 0 { 8 } else { 16 };
                let unit = reader.read(bits) as u16;
                dictionary.push(vec![unit]);
                code = dictionary.len() - 1;
                enlarge_in -= 1;
            }
            2 => return Some(String::from_utf16_lossy(&result)),
            _ => {}
        }
        if enlarge_in == 0 {
            enlarge_in = 1 << num_bits;
            num_bits += 1;
        }
        let entry = if code < dictionary.len() {
            dictionary[code].clone()
        } else if code == dictionary.len() {
            let mut entry = w.clone();
            entry.push(w[0]);
            entry
        } else {
            return None;
        };
        result.extend_from_slice(&entry);
        let mut new_entry = w;
        new_entry.push(entry[0]);
        dictionary.push(new_entry);
        enlarge_in -= 1;
        w = entry;
        if enlarge_in == 0 {
            enlarge_in = 1 << num_bits;
            num_bits += 1;
        }
    }
}

pub fn compress_wrapped(input: &str) -> String {
    let compressed = compress_to_base64(input);
    let chunks: Vec<&str> = compressed
        .as_bytes()
        .chunks(256)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
        .collect();
    chunks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector() {
        assert_eq!(compress_to_base64("Hello, world"), "BIUwNmD2A0AEDukBOYAmQ===");
        assert_eq!(
            decompress_from_base64("BIUwNmD2A0AEDukBOYAmQ===").unwrap(),
            "Hello, world"
        );
        let json = "{\"a\":\"Olá ✓ 日本 \u{1F600}\",\"b\":[1,2,3]}";
        let reference = "N4IghiBcIPIDYEOAEhkciYU9NA05kwvBuAA9kAGhACMoBtARkICZCBmAXQF8g===";
        assert_eq!(compress_to_base64(json), reference);
        assert_eq!(decompress_from_base64(reference).unwrap(), json);
    }

    #[test]
    fn roundtrip() {
        let samples = [
            "a",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "{\"type\":\"excalidraw\",\"elements\":[{\"id\":\"abc\",\"text\":\"Olá, ação ✓ 日本\"}]}",
            "ab\u{1F600}cd\u{1F600}ababab",
        ];
        for sample in samples {
            let compressed = compress_to_base64(sample);
            assert_eq!(decompress_from_base64(&compressed).unwrap(), sample);
        }
        let mut long = String::new();
        for i in 0..5000 {
            long.push_str(&format!("{{\"x\":{i},\"y\":{}}},", i * 7 % 13));
        }
        let wrapped = compress_wrapped(&long);
        assert!(wrapped.contains("\n\n"));
        assert_eq!(decompress_from_base64(&wrapped).unwrap(), long);
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;

    #[test]
    fn matches_reference_fixture() {
        let Ok(dir) = std::env::var("SOOTH_LZ_FIXTURE") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let json = std::fs::read_to_string(dir.join("scene.json")).unwrap();
        let reference = std::fs::read_to_string(dir.join("scene.lz")).unwrap();
        assert_eq!(decompress_from_base64(&reference).unwrap(), json);
        assert_eq!(compress_to_base64(&json), reference);
    }
}
