use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const CONSENT_STORE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

#[derive(Default)]
pub struct MicProbe {
    own_exe: String,
}

fn in_use(key: &RegKey) -> bool {
    let start: u64 = key.get_value("LastUsedTimeStart").unwrap_or(0);
    let stop: u64 = key.get_value("LastUsedTimeStop").unwrap_or(1);
    start > 0 && stop == 0
}

impl MicProbe {
    pub fn new() -> Self {
        let own_exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        Self { own_exe }
    }

    pub fn mic_busy(&self) -> std::io::Result<bool> {
        let root = RegKey::predef(HKEY_CURRENT_USER).open_subkey(CONSENT_STORE)?;
        for name in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&name) else { continue };
            if name == "NonPackaged" {
                for app in key.enum_keys().flatten() {
                    if !self.own_exe.is_empty() && app.to_lowercase().ends_with(&self.own_exe) {
                        continue;
                    }
                    if key.open_subkey(&app).is_ok_and(|k| in_use(&k)) {
                        return Ok(true);
                    }
                }
            } else if in_use(&key) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
