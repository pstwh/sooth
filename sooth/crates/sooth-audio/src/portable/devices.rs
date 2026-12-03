use cpal::traits::{DeviceTrait, HostTrait};

use crate::i18n::t;

pub const LOOPBACK_PREFIX: &str = "loopback:";

fn name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| t("audio.default_device").to_string())
}

pub fn default_microphone() -> Option<String> {
    cpal::default_host().default_input_device().map(|d| name(&d))
}

pub fn default_monitor() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    cpal::default_host()
        .default_output_device()
        .map(|d| format!("{LOOPBACK_PREFIX}{}", name(&d)))
}
