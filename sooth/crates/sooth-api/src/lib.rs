pub mod glass;
pub mod icons;
pub mod theme;
pub mod widgets;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

pub use egui;
pub use sooth_i18n as i18n;

pub const API_VERSION: u32 = 2;

pub const ABI_SYMBOL: &[u8] = b"sooth_plugin_abi";
pub const CREATE_SYMBOL: &[u8] = b"sooth_plugin_create";

pub fn abi_fingerprint() -> u64 {
    let mut hasher = DefaultHasher::new();
    API_VERSION.hash(&mut hasher);
    env!("SOOTH_ABI_SEED").hash(&mut hasher);
    [
        std::mem::size_of::<egui::Ui>(),
        std::mem::size_of::<egui::Context>(),
        std::mem::size_of::<egui::Memory>(),
        std::mem::size_of::<egui::Style>(),
        std::mem::size_of::<egui::Visuals>(),
        std::mem::size_of::<egui::Response>(),
        std::mem::size_of::<egui::InputState>(),
        std::mem::size_of::<egui::PlatformOutput>(),
        std::mem::size_of::<egui::Painter>(),
        std::mem::size_of::<egui::Shape>(),
        std::mem::size_of::<egui::Event>(),
        std::mem::size_of::<egui::RawInput>(),
        std::mem::size_of::<egui::FullOutput>(),
        std::mem::size_of::<egui::Options>(),
        std::mem::size_of::<egui::text::LayoutJob>(),
        std::mem::size_of::<egui::Galley>(),
        std::mem::size_of::<egui::ViewportInfo>(),
        std::mem::size_of::<egui::TextureHandle>(),
        std::mem::size_of::<egui::ColorImage>(),
        std::mem::size_of::<egui::Sense>(),
        std::mem::size_of::<egui::UiBuilder>(),
        std::mem::align_of::<egui::Ui>(),
        std::mem::size_of::<Manifest>(),
        std::mem::size_of::<CommandContext>(),
        std::mem::size_of::<FileEvent>(),
        std::mem::size_of::<EmbedRequest>(),
        std::mem::size_of::<PreviewRequest>(),
        std::mem::size_of::<MergeOutcome>(),
    ]
    .hash(&mut hasher);
    [
        std::any::TypeId::of::<egui::Memory>(),
        std::any::TypeId::of::<egui::Style>(),
        std::any::TypeId::of::<egui::widget_style::ButtonStyle>(),
        std::any::TypeId::of::<egui::DragAndDrop>(),
        std::any::TypeId::of::<egui::text_edit::TextEditState>(),
    ]
    .hash(&mut hasher);
    hasher.finish()
}

pub fn abi_description() -> String {
    format!(
        "api {API_VERSION}, egui {}",
        env!("SOOTH_EGUI_CLOSURE")
            .split(';')
            .find(|p| p.starts_with("egui "))
            .unwrap_or("?")
    )
}

#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
}

#[derive(Clone, Debug, Default)]
pub struct FileHandler {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub suffixes: Vec<String>,
    pub frontmatter_keys: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: egui::Key,
}

#[derive(Clone, Debug, Default)]
pub struct Command {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub shortcut: Option<Shortcut>,
    pub in_new_menu: bool,
    pub in_ribbon: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CommandContext {
    pub folder: Option<PathBuf>,
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct Panel {
    pub id: String,
    pub title: String,
    pub icon: String,
}

#[derive(Clone, Debug)]
pub enum FileEvent {
    Created(PathBuf),
    Modified(PathBuf),
    Deleted(PathBuf),
    Renamed { from: PathBuf, to: PathBuf },
}

#[derive(Clone, Debug)]
pub struct EmbedRequest {
    pub path: PathBuf,
    pub subpath: String,
    pub alias: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub source: PathBuf,
}

#[derive(Clone, Debug)]
pub struct PreviewRequest {
    pub key: String,
    pub path: PathBuf,
    pub data: std::sync::Arc<Vec<u8>>,
    pub width: f32,
    pub max_height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proposal {
    pub id: String,
    pub summary: String,
    pub content: String,
    pub stale: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MergeOutcome {
    pub data: Vec<u8>,
    pub summary: String,
}

pub trait Host {
    fn vault_root(&self) -> PathBuf;
    fn vault_name(&self) -> String;
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>>;
    fn read_string(&self, path: &Path) -> std::io::Result<String>;
    fn write(&mut self, path: &Path, data: &[u8]) -> std::io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
    fn modified(&self, path: &Path) -> Option<std::time::SystemTime>;
    fn files(&self) -> Vec<PathBuf>;
    fn resolve_link(&self, link: &str, from: &Path) -> Option<PathBuf>;
    fn link_text(&self, target: &Path, from: &Path) -> String;
    fn unique_path(&self, folder: &Path, stem: &str, extension: &str) -> PathBuf;
    fn attachment_path(&self, file_name: &str, from: &Path) -> PathBuf;
    fn new_note_folder(&self, from: Option<&Path>) -> PathBuf;
    fn open(&mut self, path: &Path, new_tab: bool);
    fn open_link(&mut self, link: &str, from: &Path, new_tab: bool);
    fn open_url(&mut self, url: &str);
    fn active_file(&self) -> Option<PathBuf>;
    fn insert_at_cursor(&mut self, text: &str) -> bool;
    fn notify(&mut self, message: &str);
    fn error(&mut self, message: &str);
    fn plugin_data(&self) -> Option<String>;
    fn save_plugin_data(&mut self, json: &str);
    fn obsidian_plugin_data(&self, obsidian_plugin_id: &str) -> Option<String>;
    fn proposal(&self, _path: &Path) -> Option<Proposal> {
        None
    }
    fn resolve_proposal(&mut self, _id: &str, _accepted: bool) {}
    fn cache_dir(&self) -> PathBuf;
    fn render_markdown(&mut self, ui: &mut egui::Ui, markdown: &str, source: &Path);
    fn ask_assistant(&mut self, _prompt: &str) {}
    fn is_dark(&self) -> bool;
}

pub trait FileView {
    fn ui(&mut self, ui: &mut egui::Ui, host: &mut dyn Host);
    fn path(&self) -> &Path;
    fn set_path(&mut self, path: PathBuf);
    fn is_dirty(&self) -> bool {
        false
    }
    fn save(&mut self, _host: &mut dyn Host) -> Result<(), String> {
        Ok(())
    }
    fn file_changed(&mut self, _host: &mut dyn Host) {}
    fn toolbar(&mut self, _ui: &mut egui::Ui, _host: &mut dyn Host) {}
    fn command(&mut self, _id: &str, _host: &mut dyn Host) -> bool {
        false
    }
}

pub trait Plugin {
    fn manifest(&self) -> Manifest;
    fn load(&mut self, _host: &mut dyn Host) {}
    fn set_language(&mut self, code: &str) {
        i18n::set_language_code(code);
    }
    fn unload(&mut self, _host: &mut dyn Host) {}
    fn file_handlers(&self) -> Vec<FileHandler> {
        Vec::new()
    }
    fn open_file(&mut self, _handler: &str, _path: &Path, _host: &mut dyn Host) -> Option<Box<dyn FileView>> {
        None
    }
    fn commands(&self) -> Vec<Command> {
        Vec::new()
    }
    fn run_command(&mut self, _id: &str, _context: &CommandContext, _host: &mut dyn Host) {}
    fn embed(&mut self, _ui: &mut egui::Ui, _request: &EmbedRequest, _host: &mut dyn Host) -> bool {
        false
    }
    fn code_block_languages(&self) -> Vec<String> {
        Vec::new()
    }
    fn code_block(
        &mut self,
        _ui: &mut egui::Ui,
        _language: &str,
        _source: &str,
        _note: &Path,
        _host: &mut dyn Host,
    ) -> bool {
        false
    }
    fn has_settings(&self) -> bool {
        false
    }
    fn settings_ui(&mut self, _ui: &mut egui::Ui, _host: &mut dyn Host) {}
    fn panels(&self) -> Vec<Panel> {
        Vec::new()
    }
    fn panel_ui(&mut self, _id: &str, _ui: &mut egui::Ui, _host: &mut dyn Host) {}
    fn pages(&self) -> Vec<Panel> {
        Vec::new()
    }
    fn page_ui(&mut self, _id: &str, _ui: &mut egui::Ui, _host: &mut dyn Host) {}
    fn tick(&mut self, _ctx: &egui::Context, _host: &mut dyn Host) {}
    fn file_event(&mut self, _event: &FileEvent, _host: &mut dyn Host) {}
    fn merge(
        &mut self,
        _path: &Path,
        _base: Option<&[u8]>,
        _ours: &[u8],
        _theirs: &[u8],
        _host: &mut dyn Host,
    ) -> Option<Result<MergeOutcome, String>> {
        None
    }
    fn preview(&mut self, _ui: &mut egui::Ui, _request: &PreviewRequest, _host: &mut dyn Host) -> bool {
        false
    }
}

pub type CreateFn = fn() -> Box<dyn Plugin>;
pub type AbiFn = extern "C" fn() -> u64;

#[macro_export]
macro_rules! export_plugin {
    ($constructor:expr) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn sooth_plugin_abi() -> u64 {
            $crate::abi_fingerprint()
        }

        #[unsafe(no_mangle)]
        pub fn sooth_plugin_create() -> Box<dyn $crate::Plugin> {
            Box::new($constructor)
        }
    };
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn display_name(path: &Path) -> String {
    let name = file_name(path);
    name.strip_suffix(".md").map(str::to_string).unwrap_or(name)
}
