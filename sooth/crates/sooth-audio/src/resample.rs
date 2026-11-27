pub struct Resampler {
    ratio: f64,
    position: f64,
    previous: f32,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        Self {
            ratio: input_rate as f64 / output_rate as f64,
            position: 0.0,
            previous: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if (self.ratio - 1.0).abs() < f64::EPSILON {
            out.extend_from_slice(input);
            return;
        }
        let len = input.len() as f64;
        while self.position < len {
            let index = self.position.floor() as usize;
            let frac = (self.position - index as f64) as f32;
            let a = if index == 0 { self.previous } else { input[index - 1] };
            let b = input[index];
            out.push(a + (b - a) * frac);
            self.position += self.ratio;
        }
        self.position -= len;
        self.previous = input[input.len() - 1];
    }
}

pub fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0) as i16
}
