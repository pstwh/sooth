#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelOrder {
    Bgrx,
    Rgbx,
}

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub order: PixelOrder,
    pub data: Vec<u8>,
}

pub const THUMB_WIDTH: usize = 256;
pub const THUMB_HEIGHT: usize = 144;
const SAMPLES_PER_AXIS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumb {
    pub luma: Vec<u8>,
}

impl Thumb {
    pub fn filled(value: u8) -> Self {
        Self {
            luma: vec![value; THUMB_WIDTH * THUMB_HEIGHT],
        }
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, width: usize, height: usize, value: u8) {
        for row in y..(y + height).min(THUMB_HEIGHT) {
            for column in x..(x + width).min(THUMB_WIDTH) {
                self.luma[row * THUMB_WIDTH + column] = value;
            }
        }
    }

    pub fn difference_hash(&self) -> u64 {
        let cell = |column: usize, row: usize| -> u32 {
            let x0 = column * THUMB_WIDTH / 9;
            let x1 = (column + 1) * THUMB_WIDTH / 9;
            let y0 = row * THUMB_HEIGHT / 8;
            let y1 = (row + 1) * THUMB_HEIGHT / 8;
            let mut sum = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += self.luma[y * THUMB_WIDTH + x] as u32;
                }
            }
            sum / ((x1 - x0) * (y1 - y0)) as u32
        };
        let mut hash = 0u64;
        for row in 0..8 {
            for column in 0..8 {
                hash <<= 1;
                if cell(column, row) > cell(column + 1, row) {
                    hash |= 1;
                }
            }
        }
        hash
    }
}

pub const MAX_WIDTH: u32 = 1920;
pub const MAX_HEIGHT: u32 = 1080;

fn fitted(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    if width <= max_width && height <= max_height {
        return (width, height);
    }
    let scale = (max_width as f64 / width as f64).min(max_height as f64 / height as f64);
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

fn spans(source: usize, target: usize) -> Vec<(usize, usize)> {
    (0..target)
        .map(|index| {
            let start = index * source / target;
            (start, ((index + 1) * source / target).max(start + 1))
        })
        .collect()
}

impl Frame {
    pub fn fitted_from(width: u32, height: u32, stride: usize, order: PixelOrder, data: &[u8]) -> Option<Self> {
        let row_bytes = width as usize * 4;
        if width == 0 || height == 0 || stride < row_bytes || data.len() < stride * (height as usize - 1) + row_bytes {
            return None;
        }
        let (target_width, target_height) = fitted(width, height, MAX_WIDTH, MAX_HEIGHT);
        let mut pixels = Vec::with_capacity(target_width as usize * target_height as usize * 4);
        if (target_width, target_height) == (width, height) {
            for row in 0..height as usize {
                pixels.extend_from_slice(&data[row * stride..row * stride + row_bytes]);
            }
        } else {
            let columns = spans(width as usize, target_width as usize);
            for (y0, y1) in spans(height as usize, target_height as usize) {
                for &(x0, x1) in &columns {
                    let mut sum = [0u32; 3];
                    for y in y0..y1 {
                        let row = &data[y * stride + x0 * 4..y * stride + x1 * 4];
                        for pixel in row.as_chunks::<4>().0 {
                            sum[0] += pixel[0] as u32;
                            sum[1] += pixel[1] as u32;
                            sum[2] += pixel[2] as u32;
                        }
                    }
                    let count = ((y1 - y0) * (x1 - x0)) as u32;
                    pixels.extend_from_slice(&[
                        (sum[0] / count) as u8,
                        (sum[1] / count) as u8,
                        (sum[2] / count) as u8,
                        255,
                    ]);
                }
            }
        }
        Some(Self {
            width: target_width,
            height: target_height,
            stride: target_width as usize * 4,
            order,
            data: pixels,
        })
    }

    fn rgb_at(&self, offset: usize) -> (u32, u32, u32) {
        let pixel = &self.data[offset..offset + 3];
        match self.order {
            PixelOrder::Bgrx => (pixel[2] as u32, pixel[1] as u32, pixel[0] as u32),
            PixelOrder::Rgbx => (pixel[0] as u32, pixel[1] as u32, pixel[2] as u32),
        }
    }

    pub fn thumbnail(&self) -> Thumb {
        let width = self.width as usize;
        let height = self.height as usize;
        let mut luma = Vec::with_capacity(THUMB_WIDTH * THUMB_HEIGHT);
        for row in 0..THUMB_HEIGHT {
            let y0 = row * height / THUMB_HEIGHT;
            let y1 = ((row + 1) * height / THUMB_HEIGHT).max(y0 + 1);
            for column in 0..THUMB_WIDTH {
                let x0 = column * width / THUMB_WIDTH;
                let x1 = ((column + 1) * width / THUMB_WIDTH).max(x0 + 1);
                let mut sum = 0u32;
                for sy in 0..SAMPLES_PER_AXIS {
                    let y = y0 + (y1 - y0) * (2 * sy + 1) / (2 * SAMPLES_PER_AXIS);
                    for sx in 0..SAMPLES_PER_AXIS {
                        let x = x0 + (x1 - x0) * (2 * sx + 1) / (2 * SAMPLES_PER_AXIS);
                        let (r, g, b) = self.rgb_at(y * self.stride + x * 4);
                        sum += (r * 77 + g * 150 + b * 29) >> 8;
                    }
                }
                luma.push((sum / (SAMPLES_PER_AXIS * SAMPLES_PER_AXIS) as u32) as u8);
            }
        }
        Thumb { luma }
    }

    pub fn fitted_size(&self, max_width: u32, max_height: u32) -> (u32, u32) {
        fitted(self.width, self.height, max_width, max_height)
    }

    pub fn to_rgb(&self, max_width: u32, max_height: u32) -> (Vec<u8>, u32, u32) {
        let (target_width, target_height) = self.fitted_size(max_width, max_height);
        let (out_width, out_height) = (target_width as usize, target_height as usize);
        let mut rgb = Vec::with_capacity(out_width * out_height * 3);
        let column_bounds = spans(self.width as usize, out_width);
        for (y0, y1) in spans(self.height as usize, out_height) {
            for &(x0, x1) in &column_bounds {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for sy in y0..y1 {
                    let row = sy * self.stride;
                    for sx in x0..x1 {
                        let (pr, pg, pb) = self.rgb_at(row + sx * 4);
                        r += pr;
                        g += pg;
                        b += pb;
                    }
                }
                let count = ((y1 - y0) * (x1 - x0)) as u32;
                rgb.extend_from_slice(&[(r / count) as u8, (g / count) as u8, (b / count) as u8]);
            }
        }
        (rgb, target_width, target_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Frame {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            data.extend_from_slice(&[bgr[0], bgr[1], bgr[2], 255]);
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
    fn thumbnail_reads_channel_order() {
        let red = solid(640, 360, [0, 0, 255]).thumbnail();
        let blue = solid(640, 360, [255, 0, 0]).thumbnail();
        assert_eq!(red.luma.len(), THUMB_WIDTH * THUMB_HEIGHT);
        assert!(red.luma.iter().all(|&v| v == 76));
        assert!(blue.luma.iter().all(|&v| v == 28));
    }

    #[test]
    fn downscales_preserving_aspect_and_color() {
        let frame = solid(3840, 2400, [10, 20, 30]);
        assert_eq!(frame.fitted_size(1920, 1080), (1728, 1080));
        let (rgb, width, height) = frame.to_rgb(1920, 1080);
        assert_eq!((width, height), (1728, 1080));
        assert_eq!(rgb.len(), 1728 * 1080 * 3);
        assert_eq!(&rgb[..3], &[30, 20, 10]);
        assert_eq!(solid(800, 600, [0, 0, 0]).fitted_size(1920, 1080), (800, 600));
    }

    #[test]
    fn fitted_copy_downscales_large_screens_once() {
        let source = solid(3840, 2160, [40, 80, 120]);
        let fitted = Frame::fitted_from(3840, 2160, source.stride, PixelOrder::Bgrx, &source.data).unwrap();
        assert_eq!((fitted.width, fitted.height, fitted.stride), (1920, 1080, 1920 * 4));
        assert_eq!(&fitted.data[..3], &[40, 80, 120]);
        let small = solid(1280, 720, [1, 2, 3]);
        let copied = Frame::fitted_from(1280, 720, small.stride, PixelOrder::Bgrx, &small.data).unwrap();
        assert_eq!(copied.data, small.data);
        assert!(Frame::fitted_from(10, 10, 8, PixelOrder::Bgrx, &[0; 400]).is_none());
    }

    #[test]
    fn respects_row_stride() {
        let mut frame = solid(4, 2, [0, 0, 0]);
        frame.stride = 32;
        frame.data = vec![0; 32 * 2];
        frame.data[32..35].copy_from_slice(&[255, 255, 255]);
        let (rgb, _, _) = frame.to_rgb(4, 2);
        assert_eq!(&rgb[..3], &[0, 0, 0]);
        assert_eq!(&rgb[12..15], &[255, 255, 255]);
    }

    #[test]
    fn difference_hash_separates_layouts() {
        let mut left = Thumb::filled(20);
        left.fill_rect(0, 0, THUMB_WIDTH / 2, THUMB_HEIGHT, 220);
        let mut right = Thumb::filled(20);
        right.fill_rect(THUMB_WIDTH / 2, 0, THUMB_WIDTH / 2, THUMB_HEIGHT, 220);
        assert_ne!(left.difference_hash(), right.difference_hash());
        assert_eq!(left.difference_hash(), left.clone().difference_hash());
    }
}
