#[derive(Default)]
pub struct MicProbe;

impl MicProbe {
    pub fn new() -> Self {
        Self
    }

    pub fn mic_busy(&self) -> std::io::Result<bool> {
        Ok(false)
    }
}
