use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONFIG_DIR: &str = ".obsidian";
pub const SOOTH_DIR: &str = ".sooth";

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub attachment_folder: String,
    pub new_file_location: String,
    pub new_file_folder: String,
    pub use_markdown_links: bool,
    pub new_link_format: String,
    pub always_update_links: bool,
    pub ignore_filters: Vec<String>,
    pub raw: serde_json::Map<String, Value>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            attachment_folder: "/".into(),
            new_file_location: "root".into(),
            new_file_folder: String::new(),
            use_markdown_links: false,
            new_link_format: "shortest".into(),
            always_update_links: true,
            ignore_filters: Vec::new(),
            raw: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DailyNotesConfig {
    pub folder: String,
    pub format: String,
    pub template: String,
}

#[derive(Clone, Debug, Default)]
pub struct TemplatesConfig {
    pub folder: String,
    pub date_format: String,
    pub time_format: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Bookmark {
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    Folder {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    Search {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    Heading {
        path: String,
        subpath: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    Block {
        path: String,
        subpath: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    Group {
        #[serde(default)]
        items: Vec<Bookmark>,
        #[serde(default)]
        title: String,
        #[serde(default, rename = "ctime", skip_serializing_if = "Option::is_none")]
        ctime: Option<i64>,
    },
    #[serde(other)]
    Unknown,
}

impl Bookmark {
    pub fn title(&self) -> String {
        let name_of = |path: &str| {
            let base = path.rsplit('/').next().unwrap_or(path);
            base.strip_suffix(".md").unwrap_or(base).to_string()
        };
        match self {
            Bookmark::File {
                path, title, subpath, ..
            } => title.clone().unwrap_or_else(|| {
                let base = name_of(path);
                match subpath {
                    Some(s) if !s.is_empty() => format!("{base} {s}"),
                    _ => base,
                }
            }),
            Bookmark::Folder { path, title, .. } => title.clone().unwrap_or_else(|| name_of(path)),
            Bookmark::Search { query, title, .. } => title.clone().unwrap_or_else(|| query.clone()),
            Bookmark::Heading {
                path, subpath, title, ..
            }
            | Bookmark::Block {
                path, subpath, title, ..
            } => title
                .clone()
                .unwrap_or_else(|| format!("{} {}", name_of(path), subpath)),
            Bookmark::Group { title, .. } => title.clone(),
            Bookmark::Unknown => String::new(),
        }
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Bookmark::File { path, .. }
            | Bookmark::Folder { path, .. }
            | Bookmark::Heading { path, .. }
            | Bookmark::Block { path, .. } => Some(path),
            _ => None,
        }
    }
}

fn read_json(path: &Path) -> Option<serde_json::Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn string(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

fn boolean(map: &serde_json::Map<String, Value>, key: &str) -> Option<bool> {
    map.get(key).and_then(Value::as_bool)
}

pub fn config_path(root: &Path, file: &str) -> PathBuf {
    root.join(CONFIG_DIR).join(file)
}

pub fn load_app(root: &Path) -> AppConfig {
    let mut config = AppConfig::default();
    if let Some(map) = read_json(&config_path(root, "app.json")) {
        if let Some(v) = string(&map, "attachmentFolderPath") {
            config.attachment_folder = v;
        }
        if let Some(v) = string(&map, "newFileLocation") {
            config.new_file_location = v;
        }
        if let Some(v) = string(&map, "newFileFolderPath") {
            config.new_file_folder = v;
        }
        if let Some(v) = boolean(&map, "useMarkdownLinks") {
            config.use_markdown_links = v;
        }
        if let Some(v) = string(&map, "newLinkFormat") {
            config.new_link_format = v;
        }
        if let Some(v) = boolean(&map, "alwaysUpdateLinks") {
            config.always_update_links = v;
        }
        if let Some(Value::Array(items)) = map.get("userIgnoreFilters") {
            config.ignore_filters = items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
        }
        config.raw = map;
    }
    config
}

pub fn save_app_key(root: &Path, key: &str, value: Value) -> std::io::Result<()> {
    let path = config_path(root, "app.json");
    let mut map = read_json(&path).unwrap_or_default();
    map.insert(key.to_string(), value);
    write_json(&path, &Value::Object(map))
}

pub fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

pub const LEGACY_DAILY_FOLDER: &str = "Diário";

pub fn default_daily_folder(root: &Path) -> String {
    let legacy = under_sync_base(root, LEGACY_DAILY_FOLDER);
    if root.join(&legacy).is_dir() {
        legacy
    } else {
        under_sync_base(root, crate::i18n::t("vault.daily_folder"))
    }
}
pub const DEFAULT_DAILY_FORMAT: &str = "YYYY/MM/DD/YYYY-MM-DD";

fn daily_configured(map: &serde_json::Map<String, Value>) -> bool {
    string(map, "folder").is_some_and(|f| !f.trim().is_empty())
        || string(map, "format").is_some_and(|f| !f.trim().is_empty())
}

pub fn sync_base(root: &Path) -> String {
    let sooth = read_json(&root.join(".sooth").join("sync.json"));
    let obsidian = read_json(&config_path(root, "plugins/obsidian-git/data.json"));
    sooth
        .or(obsidian)
        .and_then(|map| string(&map, "basePath"))
        .map(|base| crate::normalize(&base))
        .unwrap_or_default()
}

pub fn under_sync_base(root: &Path, folder: &str) -> String {
    let base = sync_base(root);
    let folder = crate::normalize(folder);
    if base.is_empty() || folder == base || folder.starts_with(&format!("{base}/")) {
        folder
    } else {
        crate::normalize(&format!("{base}/{folder}"))
    }
}

pub fn load_daily(root: &Path) -> DailyNotesConfig {
    let map = read_json(&config_path(root, "daily-notes.json")).unwrap_or_default();
    let configured = daily_configured(&map);
    DailyNotesConfig {
        folder: if configured {
            string(&map, "folder").unwrap_or_default()
        } else {
            default_daily_folder(root)
        },
        format: string(&map, "format")
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| if configured { "YYYY-MM-DD" } else { DEFAULT_DAILY_FORMAT }.into()),
        template: string(&map, "template").unwrap_or_default(),
    }
}

pub fn remember_daily(root: &Path, config: &DailyNotesConfig) -> std::io::Result<()> {
    let map = read_json(&config_path(root, "daily-notes.json")).unwrap_or_default();
    if daily_configured(&map) {
        return Ok(());
    }
    save_daily(root, config)
}

pub fn save_daily(root: &Path, config: &DailyNotesConfig) -> std::io::Result<()> {
    let path = config_path(root, "daily-notes.json");
    let mut map = read_json(&path).unwrap_or_default();
    map.insert("folder".into(), Value::String(config.folder.clone()));
    map.insert("format".into(), Value::String(config.format.clone()));
    map.insert("template".into(), Value::String(config.template.clone()));
    write_json(&path, &Value::Object(map))
}

pub fn load_templates(root: &Path) -> TemplatesConfig {
    let map = read_json(&config_path(root, "templates.json")).unwrap_or_default();
    TemplatesConfig {
        folder: string(&map, "folder").unwrap_or_default(),
        date_format: string(&map, "dateFormat")
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| "YYYY-MM-DD".into()),
        time_format: string(&map, "timeFormat")
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| "HH:mm".into()),
    }
}

pub fn save_templates(root: &Path, config: &TemplatesConfig) -> std::io::Result<()> {
    let path = config_path(root, "templates.json");
    let mut map = read_json(&path).unwrap_or_default();
    map.insert("folder".into(), Value::String(config.folder.clone()));
    map.insert("dateFormat".into(), Value::String(config.date_format.clone()));
    map.insert("timeFormat".into(), Value::String(config.time_format.clone()));
    write_json(&path, &Value::Object(map))
}

impl Bookmark {
    pub fn from_value(value: &Value) -> Bookmark {
        serde_json::from_value(value.clone()).unwrap_or(Bookmark::Unknown)
    }

    pub fn to_value(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut value
            && !map.contains_key("ctime")
        {
            map.insert("ctime".into(), Value::from(chrono::Utc::now().timestamp_millis()));
        }
        value
    }
}

pub fn load_bookmarks(root: &Path) -> Vec<Value> {
    let Some(map) = read_json(&config_path(root, "bookmarks.json")) else {
        return Vec::new();
    };
    match map.get("items") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    }
}

pub fn save_bookmarks(root: &Path, items: &[Value]) -> std::io::Result<()> {
    let path = config_path(root, "bookmarks.json");
    let mut map = read_json(&path).unwrap_or_default();
    map.insert("items".into(), Value::Array(items.to_vec()));
    write_json(&path, &Value::Object(map))
}

pub fn obsidian_plugin_data(root: &Path, plugin_id: &str) -> Option<String> {
    std::fs::read_to_string(root.join(CONFIG_DIR).join("plugins").join(plugin_id).join("data.json")).ok()
}

pub fn community_plugins(root: &Path) -> Vec<String> {
    std::fs::read_to_string(config_path(root, "community-plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn core_plugin_enabled(root: &Path, id: &str) -> Option<bool> {
    let text = std::fs::read_to_string(config_path(root, "core-plugins.json")).ok()?;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Array(items) => Some(items.iter().any(|v| v.as_str() == Some(id))),
        Value::Object(map) => map.get(id).and_then(Value::as_bool),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_roundtrip() {
        let json = r#"[{"type":"file","ctime":1,"path":"a/b.md"},{"type":"group","ctime":2,"items":[{"type":"search","ctime":3,"query":"tag:#x"}],"title":"G"},{"type":"graph","ctime":4}]"#;
        let items: Vec<Bookmark> = serde_json::from_str(json).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].title(), "b");
        assert!(matches!(items[2], Bookmark::Unknown));
    }
}
