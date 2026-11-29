use serde::{Deserialize, Serialize};
use serde_json::Value;
use sooth_api::Host;

pub const OBSIDIAN_ID: &str = "obsidian-excalidraw-plugin";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Overrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compress: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_excalidraw_extension: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark_canvas: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolbar_pinned: Option<bool>,
}

pub fn toolbar_pinned(host: &dyn Host) -> bool {
    Settings::load(host).overrides.toolbar_pinned.unwrap_or(false)
}

pub fn set_toolbar_pinned(host: &mut dyn Host, pinned: bool) {
    let mut settings = Settings::load(host);
    settings.overrides.toolbar_pinned = pinned.then_some(true);
    settings.save(host);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub folder: String,
    pub compress: bool,
    pub prefix: String,
    pub date_format: String,
    pub use_excalidraw_extension: bool,
    pub template_path: String,
    pub dark_canvas: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            folder: "Excalidraw".into(),
            compress: true,
            prefix: "Drawing ".into(),
            date_format: "YYYY-MM-DD HH.mm.ss".into(),
            use_excalidraw_extension: true,
            template_path: "Excalidraw/Template.excalidraw".into(),
            dark_canvas: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub overrides: Overrides,
    pub obsidian: Config,
    pub has_obsidian: bool,
}

impl Settings {
    pub fn load(host: &dyn Host) -> Self {
        let overrides = host
            .plugin_data()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let mut obsidian = Config::default();
        let data: Option<Value> = host
            .obsidian_plugin_data(OBSIDIAN_ID)
            .and_then(|json| serde_json::from_str(&json).ok());
        let has_obsidian = data.is_some();
        if let Some(data) = data {
            let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_string);
            let flag = |key: &str| data.get(key).and_then(Value::as_bool);
            if let Some(v) = text("folder") {
                obsidian.folder = v;
            }
            if let Some(v) = flag("compress") {
                obsidian.compress = v;
            }
            if let Some(v) = text("drawingFilenamePrefix") {
                obsidian.prefix = v;
            }
            if let Some(v) = text("drawingFilenameDateTime") {
                obsidian.date_format = v;
            }
            if let Some(v) = flag("useExcalidrawExtension") {
                obsidian.use_excalidraw_extension = v;
            }
            if let Some(v) = text("templateFilePath") {
                obsidian.template_path = v;
            }
        }
        Self {
            overrides,
            obsidian,
            has_obsidian,
        }
    }

    pub fn effective(&self) -> Config {
        let o = &self.overrides;
        let base = &self.obsidian;
        Config {
            folder: o.folder.clone().unwrap_or_else(|| base.folder.clone()),
            compress: o.compress.unwrap_or(base.compress),
            prefix: o.prefix.clone().unwrap_or_else(|| base.prefix.clone()),
            date_format: o.date_format.clone().unwrap_or_else(|| base.date_format.clone()),
            use_excalidraw_extension: o.use_excalidraw_extension.unwrap_or(base.use_excalidraw_extension),
            template_path: o.template_path.clone().unwrap_or_else(|| base.template_path.clone()),
            dark_canvas: o.dark_canvas.unwrap_or(base.dark_canvas),
        }
    }

    pub fn save(&self, host: &mut dyn Host) {
        if let Ok(json) = serde_json::to_string_pretty(&self.overrides) {
            host.save_plugin_data(&json);
        }
    }
}
