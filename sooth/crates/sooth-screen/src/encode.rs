use crate::frame::{Frame, MAX_HEIGHT, MAX_WIDTH};

const QUALITY: f32 = 70.0;
const METHOD: i32 = 4;

pub struct Encoded {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn encode(frame: &Frame) -> Result<Encoded, String> {
    let (rgb, width, height) = frame.to_rgb(MAX_WIDTH, MAX_HEIGHT);
    let mut config = webp::WebPConfig::new().map_err(|_| "libwebp config failed".to_string())?;
    config.lossless = 0;
    config.method = METHOD;
    config.quality = QUALITY;
    let bytes = webp::Encoder::from_rgb(&rgb, width, height)
        .encode_advanced(&config)
        .map_err(|err| format!("webp encode failed: {err:?}"))?;
    Ok(Encoded {
        bytes: bytes.to_vec(),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::PixelOrder;

    fn frame(width: u32, height: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Frame {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(&pixel(x, y));
            }
        }
        Frame {
            width,
            height,
            stride: width as usize * 4,
            order: PixelOrder::Bgrx,
            data,
        }
    }

    #[test]
    fn flat_content_is_small() {
        let encoded = encode(&frame(1920, 1080, |x, y| {
            if (y / 20) % 3 == 0 && x < 1200 {
                [230, 230, 230, 255]
            } else {
                [30, 30, 30, 255]
            }
        }))
        .unwrap();
        assert!(encoded.bytes.len() < 60 * 1024, "{} bytes", encoded.bytes.len());
        assert_eq!(&encoded.bytes[..4], b"RIFF");
        assert_eq!(&encoded.bytes[8..12], b"WEBP");
    }

    #[test]
    fn large_screens_are_downscaled() {
        let mut state = 0x2545_f491_u32;
        let encoded = encode(&frame(2560, 1440, |_, _| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let b = state.to_le_bytes();
            [b[0], b[1], b[2], 255]
        }))
        .unwrap();
        assert_eq!((encoded.width, encoded.height), (1920, 1080));
    }
}
