use std::path::PathBuf;

use crate::i18n::t;

fn entry_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default();
    base.join("autostart").join("sooth.desktop")
}

pub fn supported() -> bool {
    cfg!(target_os = "linux")
}

pub fn enabled() -> bool {
    entry_path().is_file()
}

fn entry(exe: &std::path::Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=sooth\nComment={}\nExec=\"{}\"\nIcon=sooth\nTerminal=false\nStartupWMClass=sooth\nX-GNOME-Autostart-enabled=true\n",
        t("startup.desktop_comment"),
        exe.display()
    )
}

pub fn set(enabled: bool) -> std::io::Result<()> {
    let path = entry_path();
    if !enabled {
        return match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, entry(&exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_points_to_the_running_binary() {
        let text = entry(std::path::Path::new("/home/me/.local/bin/sooth"));
        assert!(text.contains("Exec=\"/home/me/.local/bin/sooth\""));
        assert!(text.contains("Icon=sooth"));
        assert!(text.contains("StartupWMClass=sooth"));
    }
}
