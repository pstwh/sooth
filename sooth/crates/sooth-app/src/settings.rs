use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(appdata).join("sooth");
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("sooth")
}

pub fn data_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(appdata).join("sooth");
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("share"))
        .join("sooth")
}

const LEGACY_NAME: &str = "truth";

fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    if !to.exists() && std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            move_dir(&entry.path(), &target)?;
        } else if !target.exists() && std::fs::rename(entry.path(), &target).is_err() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    std::fs::remove_dir_all(from)
}

pub fn migrate_legacy() {
    for dir in [config_dir(), data_dir()] {
        let Some(parent) = dir.parent() else {
            continue;
        };
        let legacy = parent.join(LEGACY_NAME);
        if legacy.is_dir() {
            let _ = move_dir(&legacy, &dir);
        }
    }
    let old_prefix = format!("lib{LEGACY_NAME}_");
    let old_prefix = old_prefix.as_str();
    for entry in std::fs::read_dir(default_plugin_dir()).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(old_prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let config = config_dir().join("config.json");
    if let Ok(text) = std::fs::read_to_string(&config) {
        let legacy_data = data_dir().with_file_name(LEGACY_NAME);
        let updated = text.replace(
            &legacy_data.to_string_lossy().to_string(),
            &data_dir().to_string_lossy(),
        );
        if updated != text {
            let _ = std::fs::write(&config, updated);
        }
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn merges_legacy_folder_into_existing_one() {
        let base = std::env::temp_dir().join(format!("sooth-migrate-{}", std::process::id()));
        let legacy = base.join("old");
        let current = base.join("new");
        std::fs::create_dir_all(legacy.join("plugins")).unwrap();
        std::fs::create_dir_all(current.join("plugins")).unwrap();
        std::fs::write(legacy.join("config.json"), "old").unwrap();
        std::fs::write(legacy.join("plugins").join("a.so"), "a").unwrap();
        std::fs::write(current.join("plugins").join("b.so"), "b").unwrap();
        move_dir(&legacy, &current).unwrap();
        assert!(!legacy.exists());
        assert_eq!(std::fs::read_to_string(current.join("config.json")).unwrap(), "old");
        assert!(current.join("plugins").join("a.so").exists());
        assert!(current.join("plugins").join("b.so").exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}

pub fn migrate_vault(root: &Path) {
    let legacy = root.join(format!(".{LEGACY_NAME}"));
    let current = root.join(sooth_vault::config::SOOTH_DIR);
    if legacy.is_dir() && !current.exists() {
        let _ = std::fs::rename(legacy, current);
    }
}

pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

pub fn default_plugin_dir() -> PathBuf {
    data_dir().join("plugins")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioSettings {
    pub auto_record: bool,
    pub screen_auto: bool,
    pub screen_manual: bool,
    pub min_seconds: i64,
    pub mix_mode: String,
    pub meetings_folder: String,
    pub auto_transcribe: bool,
    pub stt_mode: String,
    pub stt_url: String,
    pub stt_language: String,
    pub local_model: String,
    pub llama_bin: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            auto_record: false,
            screen_auto: true,
            screen_manual: false,
            min_seconds: 20,
            mix_mode: "stereo_split".into(),
            meetings_folder: "Reuniões".into(),
            auto_transcribe: false,
            stt_mode: "remote".into(),
            stt_url: "http://127.0.0.1:8765".into(),
            stt_language: "pt".into(),
            local_model: sooth_transcribe::local::DEFAULT_MODEL.into(),
            llama_bin: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct McpServer {
    pub name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub vaults: Vec<String>,
    pub last_vault: Option<String>,
    pub theme: String,
    pub plugin_dirs: Vec<String>,
    pub disabled_plugins: Vec<String>,
    pub editor_font_size: f32,
    pub readable_width: bool,
    pub default_mode: String,
    pub show_line_numbers: bool,
    pub left_width: f32,
    pub right_width: f32,
    pub right_open: bool,
    pub left_open: bool,
    pub keep_in_tray: bool,
    pub github_token: String,
    pub audio: AudioSettings,
    pub graph_show_attachments: bool,
    pub graph_show_orphans: bool,
    pub graph_show_tags: bool,
    pub sort_mode: String,
    pub mcp_http: bool,
    pub mcp_port: String,
    pub mcp_servers: Vec<McpServer>,
    pub assistant_agent: String,
    pub assistant_command: String,
    pub briefing: bool,
    pub briefing_dismissed: String,
    pub pdf_style: String,
    pub pdf_size: String,
    pub pdf_landscape: bool,
    pub pdf_title: bool,
    pub pdf_open: bool,
    pub pdf_dir: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            vaults: Vec::new(),
            last_vault: None,
            theme: "system".into(),
            plugin_dirs: Vec::new(),
            disabled_plugins: Vec::new(),
            editor_font_size: 15.0,
            readable_width: true,
            default_mode: "source".into(),
            show_line_numbers: false,
            left_width: 270.0,
            right_width: 290.0,
            right_open: true,
            left_open: true,
            keep_in_tray: false,
            github_token: String::new(),
            audio: AudioSettings::default(),
            graph_show_attachments: false,
            graph_show_orphans: true,
            graph_show_tags: false,
            sort_mode: "name".into(),
            mcp_http: false,
            mcp_port: "8976".into(),
            mcp_servers: Vec::new(),
            assistant_agent: String::new(),
            assistant_command: String::new(),
            briefing: true,
            briefing_dismissed: String::new(),
            pdf_style: "padrao".into(),
            pdf_size: "A4".into(),
            pdf_landscape: false,
            pdf_title: true,
            pdf_open: true,
            pdf_dir: String::new(),
        }
    }
}

impl AppSettings {
    fn path() -> PathBuf {
        config_dir().join("config.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let temp = path.with_extension("json.tmp");
            if std::fs::write(&temp, text).is_ok() {
                let _ = std::fs::rename(&temp, &path);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }

    pub fn remember_vault(&mut self, path: &str) {
        self.vaults.retain(|v| v != path);
        self.vaults.insert(0, path.to_string());
        self.last_vault = Some(path.to_string());
    }

    pub fn plugin_search_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(env) = std::env::var_os("SOOTH_PLUGINS") {
            dirs.extend(std::env::split_paths(&env));
        }
        dirs.extend(
            self.plugin_dirs
                .iter()
                .filter(|d| !d.trim().is_empty())
                .map(PathBuf::from),
        );
        dirs.push(crate::services::plugin_install::installed_dir());
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        {
            dirs.push(exe_dir.join("plugins"));
            if let Some(prefix) = exe_dir.parent() {
                dirs.push(prefix.join("share").join("sooth").join("plugins"));
            }
            dirs.push(exe_dir);
        }
        dirs.push(default_plugin_dir());
        let mut unique = Vec::new();
        for dir in dirs {
            if !unique.contains(&dir) {
                unique.push(dir);
            }
        }
        unique
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceState {
    pub tabs: Vec<String>,
    pub active: usize,
    pub expanded: Vec<String>,
    pub recent: Vec<String>,
    pub left_tab: String,
    pub right_tab: String,
}

impl WorkspaceState {
    fn path(vault_root: &std::path::Path) -> PathBuf {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        vault_root.hash(&mut hasher);
        let name = vault_root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        data_dir()
            .join("workspaces")
            .join(format!("{name}-{:016x}.json", hasher.finish()))
    }

    pub fn load(vault_root: &std::path::Path) -> Self {
        std::fs::read_to_string(Self::path(vault_root))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, vault_root: &std::path::Path) {
        let path = Self::path(vault_root);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}
