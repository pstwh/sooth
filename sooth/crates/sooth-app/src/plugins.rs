use std::path::{Path, PathBuf};

use sooth_api::{
    Command, CommandContext, EmbedRequest, FileEvent, FileHandler, FileView, Host, Manifest, Panel, Plugin,
};
use sooth_vault::Vault;

use crate::i18n::{t, tf};
use crate::markdown::render::{self, Env};
use crate::media::Media;

#[derive(Clone, Debug)]
pub enum HostAction {
    Open { path: String, new_tab: bool },
    ResolveProposal { id: String, accepted: bool, applied: bool },
    OpenLink { link: String, from: String, new_tab: bool },
    InsertAtCursor(String),
    Notify(String),
    Error(String),
    Written(String),
    ToggleTask { path: String, line: usize },
    Transcribe(String),
    OpenTag(String),
    OpenUrl(String),
    AskAssistant(String),
    ScrollTo { path: String, line: usize },
}

pub struct LoadedPlugin {
    pub manifest: Manifest,
    pub path: PathBuf,
    pub plugin: Option<Box<dyn Plugin>>,
    pub handlers: Vec<FileHandler>,
    pub commands: Vec<Command>,
    pub panels: Vec<Panel>,
    pub pages: Vec<Panel>,
    pub languages: Vec<String>,
    pub has_settings: bool,
    pub enabled: bool,
    pub loaded_for: Option<PathBuf>,
}

impl LoadedPlugin {
    fn refresh(&mut self) {
        if let Some(plugin) = &self.plugin {
            self.manifest = plugin.manifest();
            self.handlers = plugin.file_handlers();
            self.commands = plugin.commands();
            self.panels = plugin.panels();
            self.pages = plugin.pages();
            self.languages = plugin.code_block_languages();
            self.has_settings = plugin.has_settings();
        }
    }
}

#[derive(Default)]
pub struct PluginManager {
    pub plugins: Vec<LoadedPlugin>,
    pub errors: Vec<(PathBuf, String)>,
    pub searched: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct PendingProposal {
    pub proposal: sooth_vault::proposals::Proposal,
    pub stale: bool,
}

pub static PROPOSALS: std::sync::RwLock<Vec<PendingProposal>> = std::sync::RwLock::new(Vec::new());

pub fn pending_for(path: &str) -> Option<PendingProposal> {
    PROPOSALS
        .read()
        .ok()
        .and_then(|list| list.iter().rev().find(|p| p.proposal.path == path).cloned())
}

pub struct Context<'a> {
    pub vault: &'a Vault,
    pub media: &'a mut Media,
    pub actions: &'a mut Vec<HostAction>,
    pub active_file: Option<String>,
    pub has_editor: bool,
    pub dark: bool,
}

pub struct Bridge<'a, 'b> {
    pub cx: &'b mut Context<'a>,
    pub plugin_id: String,
}

impl Bridge<'_, '_> {
    fn rel(&self, path: &Path) -> String {
        if path.is_absolute() {
            self.cx.vault.rel(path).unwrap_or_default()
        } else {
            sooth_vault::normalize(&path.to_string_lossy())
        }
    }

    fn data_path(&self) -> PathBuf {
        self.cx
            .vault
            .root
            .join(sooth_vault::config::SOOTH_DIR)
            .join("plugins")
            .join(&self.plugin_id)
            .join("data.json")
    }
}

impl Host for Bridge<'_, '_> {
    fn vault_root(&self) -> PathBuf {
        self.cx.vault.root.clone()
    }

    fn vault_name(&self) -> String {
        self.cx.vault.name()
    }

    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.cx.vault.abs(&self.rel(path)))
    }

    fn read_string(&self, path: &Path) -> std::io::Result<String> {
        let bytes = self.read(path)?;
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    fn write(&mut self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        let rel = self.rel(path);
        if rel.is_empty() {
            return Err(std::io::Error::other(t("plugins.invalid_path")));
        }
        let abs = self.cx.vault.abs(&rel);
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = abs.with_file_name(format!(".{}.sooth-tmp", sooth_vault::name_of(&rel)));
        std::fs::write(&temp, data)?;
        if std::fs::rename(&temp, &abs).is_err() {
            let _ = std::fs::remove_file(&temp);
            std::fs::write(&abs, data)?;
        }
        self.cx.actions.push(HostAction::Written(rel));
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        let rel = self.rel(path);
        self.cx.vault.exists(&rel) || self.cx.vault.abs(&rel).exists()
    }

    fn modified(&self, path: &Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(self.cx.vault.abs(&self.rel(path)))
            .ok()?
            .modified()
            .ok()
    }

    fn files(&self) -> Vec<PathBuf> {
        self.cx.vault.files.keys().map(PathBuf::from).collect()
    }

    fn resolve_link(&self, link: &str, from: &Path) -> Option<PathBuf> {
        let (target, _, _) = sooth_vault::parse::parse_link_target(link);
        self.cx.vault.resolve(&target, &self.rel(from)).map(PathBuf::from)
    }

    fn link_text(&self, target: &Path, from: &Path) -> String {
        self.cx.vault.link_text(&self.rel(target), &self.rel(from))
    }

    fn unique_path(&self, folder: &Path, stem: &str, extension: &str) -> PathBuf {
        PathBuf::from(self.cx.vault.unique_path(&self.rel(folder), stem, extension))
    }

    fn attachment_path(&self, file_name: &str, from: &Path) -> PathBuf {
        PathBuf::from(self.cx.vault.attachment_path(file_name, &self.rel(from)))
    }

    fn new_note_folder(&self, from: Option<&Path>) -> PathBuf {
        let from = from.map(|p| self.rel(p));
        PathBuf::from(self.cx.vault.new_note_folder(from.as_deref()))
    }

    fn open(&mut self, path: &Path, new_tab: bool) {
        let path = self.rel(path);
        self.cx.actions.push(HostAction::Open { path, new_tab });
    }

    fn open_link(&mut self, link: &str, from: &Path, new_tab: bool) {
        let from = self.rel(from);
        self.cx.actions.push(HostAction::OpenLink {
            link: link.to_string(),
            from,
            new_tab,
        });
    }

    fn open_url(&mut self, url: &str) {
        self.cx.actions.push(HostAction::OpenUrl(url.to_string()));
    }

    fn ask_assistant(&mut self, prompt: &str) {
        self.cx.actions.push(HostAction::AskAssistant(prompt.to_string()));
    }

    fn active_file(&self) -> Option<PathBuf> {
        self.cx.active_file.as_ref().map(PathBuf::from)
    }

    fn insert_at_cursor(&mut self, text: &str) -> bool {
        if !self.cx.has_editor {
            return false;
        }
        self.cx.actions.push(HostAction::InsertAtCursor(text.to_string()));
        true
    }

    fn notify(&mut self, message: &str) {
        self.cx.actions.push(HostAction::Notify(message.to_string()));
    }

    fn error(&mut self, message: &str) {
        self.cx.actions.push(HostAction::Error(message.to_string()));
    }

    fn plugin_data(&self) -> Option<String> {
        std::fs::read_to_string(self.data_path()).ok()
    }

    fn save_plugin_data(&mut self, json: &str) {
        let path = self.data_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(err) = std::fs::write(path, json) {
            self.cx.actions.push(HostAction::Error(err.to_string()));
        }
    }

    fn proposal(&self, path: &Path) -> Option<sooth_api::Proposal> {
        let pending = pending_for(&self.rel(path))?;
        Some(sooth_api::Proposal {
            id: pending.proposal.id,
            summary: pending.proposal.summary,
            content: pending.proposal.content,
            stale: pending.stale,
        })
    }

    fn resolve_proposal(&mut self, id: &str, accepted: bool) {
        self.cx.actions.push(HostAction::ResolveProposal {
            id: id.to_string(),
            accepted,
            applied: true,
        });
    }

    fn obsidian_plugin_data(&self, obsidian_plugin_id: &str) -> Option<String> {
        sooth_vault::config::obsidian_plugin_data(&self.cx.vault.root, obsidian_plugin_id)
    }

    fn cache_dir(&self) -> PathBuf {
        let dir = crate::settings::cache_dir().join("plugins").join(&self.plugin_id);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn render_markdown(&mut self, ui: &mut egui::Ui, markdown: &str, source: &Path) {
        let source = self.rel(source);
        let mut env = Env {
            vault: self.cx.vault,
            media: self.cx.media,
            actions: self.cx.actions,
            plugins: None,
            source: &source,
            depth: 1,
            font_size: 14.5,
            dark: self.cx.dark,
            line_marks: None,
            find: "",
        };
        render::render(ui, markdown, &mut env, 0);
    }

    fn is_dark(&self) -> bool {
        self.cx.dark
    }
}

impl PluginManager {
    pub fn discover(&mut self, dirs: &[PathBuf], disabled: &[String]) {
        self.searched = dirs.to_vec();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| sooth_tools::host::is_plugin_library(p))
                .collect();
            paths.sort();
            for path in paths {
                let canonical = path.canonicalize().unwrap_or(path.clone());
                if self.plugins.iter().any(|p| p.path == canonical) || self.errors.iter().any(|(p, _)| *p == canonical)
                {
                    continue;
                }
                match load_library(&canonical) {
                    Ok(mut plugin) => {
                        plugin.set_language(sooth_i18n::language().code());
                        let manifest = plugin.manifest();
                        if self.plugins.iter().any(|p| p.manifest.id == manifest.id) {
                            self.errors
                                .push((canonical, tf("plugins.already_loaded", &[("id", &manifest.id)])));
                            continue;
                        }
                        let enabled = !disabled.contains(&manifest.id);
                        self.plugins.push(LoadedPlugin {
                            handlers: plugin.file_handlers(),
                            commands: plugin.commands(),
                            panels: plugin.panels(),
                            pages: plugin.pages(),
                            languages: plugin.code_block_languages(),
                            has_settings: plugin.has_settings(),
                            manifest,
                            path: canonical,
                            plugin: Some(plugin),
                            enabled,
                            loaded_for: None,
                        });
                    }
                    Err(err) => self.errors.push((canonical, err)),
                }
            }
        }
    }

    pub fn with<R>(
        &mut self,
        index: usize,
        cx: &mut Context<'_>,
        call: impl FnOnce(&mut dyn Plugin, &mut dyn Host) -> R,
    ) -> Option<R> {
        let entry = self.plugins.get_mut(index)?;
        if !entry.enabled {
            return None;
        }
        let mut plugin = entry.plugin.take()?;
        let id = entry.manifest.id.clone();
        let result = {
            let mut bridge = Bridge { cx, plugin_id: id };
            call(plugin.as_mut(), &mut bridge)
        };
        if let Some(entry) = self.plugins.get_mut(index) {
            entry.plugin = Some(plugin);
        }
        Some(result)
    }

    pub fn ensure_loaded(&mut self, cx: &mut Context<'_>) {
        let root = cx.vault.root.clone();
        for index in 0..self.plugins.len() {
            let entry = &self.plugins[index];
            if !entry.enabled || entry.loaded_for.as_ref() == Some(&root) {
                continue;
            }
            let language = sooth_i18n::language().code();
            self.with(index, cx, |plugin, host| {
                plugin.set_language(language);
                plugin.load(host)
            });
            if let Some(entry) = self.plugins.get_mut(index) {
                entry.loaded_for = Some(root.clone());
                entry.refresh();
            }
        }
    }

    pub fn set_language(&mut self, code: &str) {
        for entry in &mut self.plugins {
            if let Some(plugin) = entry.plugin.as_mut() {
                plugin.set_language(code);
            }
            if entry.loaded_for.is_some() {
                entry.refresh();
            }
        }
    }

    pub fn unload_all(&mut self, cx: &mut Context<'_>) {
        for index in 0..self.plugins.len() {
            if self.plugins[index].loaded_for.is_some() {
                self.with(index, cx, |plugin, host| plugin.unload(host));
                self.plugins[index].loaded_for = None;
            }
        }
    }

    pub fn handles_content(&self, rel: &str, content: &[u8]) -> bool {
        let lower = rel.to_lowercase();
        let frontmatter = std::str::from_utf8(content)
            .ok()
            .and_then(|text| sooth_vault::parse::split_frontmatter(text).map(|(yaml, _, _)| yaml.to_string()))
            .and_then(|yaml| sooth_vault::parse::parse_frontmatter(&yaml));
        self.plugins
            .iter()
            .filter(|p| p.enabled && p.loaded_for.is_some())
            .any(|entry| {
                entry.handlers.iter().any(|handler| {
                    handler.suffixes.iter().any(|s| lower.ends_with(&s.to_lowercase()))
                        || handler.frontmatter_keys.iter().any(|key| {
                            frontmatter
                                .as_ref()
                                .and_then(|f| f.as_object())
                                .is_some_and(|map| map.contains_key(key))
                        })
                })
            })
    }

    pub fn preview(&mut self, ui: &mut egui::Ui, request: &sooth_api::PreviewRequest, cx: &mut Context<'_>) -> bool {
        for index in 0..self.plugins.len() {
            if self.plugins[index].loaded_for.is_none() {
                continue;
            }
            if self.with(index, cx, |plugin, host| plugin.preview(ui, request, host)) == Some(true) {
                return true;
            }
        }
        false
    }

    pub fn merge(
        &mut self,
        path: &str,
        base: Option<&[u8]>,
        ours: &[u8],
        theirs: &[u8],
        cx: &mut Context<'_>,
    ) -> Option<Result<sooth_api::MergeOutcome, String>> {
        let path = PathBuf::from(path);
        for index in 0..self.plugins.len() {
            if self.plugins[index].loaded_for.is_none() {
                continue;
            }
            if let Some(Some(result)) =
                self.with(index, cx, |plugin, host| plugin.merge(&path, base, ours, theirs, host))
            {
                return Some(result);
            }
        }
        None
    }

    pub fn handler_icon(&self, vault: &Vault, rel: &str) -> Option<String> {
        let (index, id) = self.handler_for(vault, rel)?;
        self.plugins
            .get(index)?
            .handlers
            .iter()
            .find(|h| h.id == id)
            .map(|h| h.icon.clone())
            .filter(|icon| !icon.is_empty())
    }

    pub fn handler_for(&self, vault: &Vault, rel: &str) -> Option<(usize, String)> {
        let lower = rel.to_lowercase();
        let mut best: Option<(usize, String, usize)> = None;
        for (index, entry) in self.plugins.iter().enumerate() {
            if !entry.enabled || entry.plugin.is_none() && entry.loaded_for.is_none() {
                continue;
            }
            for handler in &entry.handlers {
                for suffix in &handler.suffixes {
                    if lower.ends_with(&suffix.to_lowercase()) && best.as_ref().is_none_or(|b| suffix.len() > b.2) {
                        best = Some((index, handler.id.clone(), suffix.len()));
                    }
                }
                if best.is_none()
                    && !handler.frontmatter_keys.is_empty()
                    && let Some(note) = vault.notes.get(rel)
                    && handler
                        .frontmatter_keys
                        .iter()
                        .any(|k| note.meta.has_frontmatter_key(k))
                {
                    best = Some((index, handler.id.clone(), 0));
                }
            }
        }
        best.map(|(index, id, _)| (index, id))
    }

    pub fn open_view(
        &mut self,
        index: usize,
        handler: &str,
        rel: &str,
        cx: &mut Context<'_>,
    ) -> Option<Box<dyn FileView>> {
        let path = PathBuf::from(rel);
        self.with(index, cx, |plugin, host| plugin.open_file(handler, &path, host))
            .flatten()
    }

    pub fn embed(&mut self, ui: &mut egui::Ui, request: &EmbedRequest, cx: &mut Context<'_>) -> bool {
        let rel = request.path.to_string_lossy().to_string();
        let Some((index, _)) = self.handler_for(cx.vault, &rel) else {
            return false;
        };
        self.with(index, cx, |plugin, host| plugin.embed(ui, request, host))
            .unwrap_or(false)
    }

    pub fn code_block(
        &mut self,
        ui: &mut egui::Ui,
        language: &str,
        source: &str,
        note: &str,
        cx: &mut Context<'_>,
    ) -> bool {
        let lower = language.to_lowercase();
        let Some(index) = self
            .plugins
            .iter()
            .position(|p| p.enabled && p.languages.iter().any(|l| l.to_lowercase() == lower))
        else {
            return false;
        };
        let note = PathBuf::from(note);
        self.with(index, cx, |plugin, host| {
            plugin.code_block(ui, language, source, &note, host)
        })
        .unwrap_or(false)
    }

    pub fn run_command(&mut self, index: usize, id: &str, context: &CommandContext, cx: &mut Context<'_>) {
        self.with(index, cx, |plugin, host| plugin.run_command(id, context, host));
    }

    pub fn file_event(&mut self, event: &FileEvent, cx: &mut Context<'_>) {
        for index in 0..self.plugins.len() {
            if self.plugins[index].loaded_for.is_some() {
                self.with(index, cx, |plugin, host| plugin.file_event(event, host));
            }
        }
    }

    pub fn tick(&mut self, ctx: &egui::Context, cx: &mut Context<'_>) {
        for index in 0..self.plugins.len() {
            if self.plugins[index].loaded_for.is_some() {
                self.with(index, cx, |plugin, host| plugin.tick(ctx, host));
            }
        }
    }

    pub fn all_commands(&self) -> Vec<(usize, Command)> {
        self.plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.enabled && p.loaded_for.is_some())
            .flat_map(|(index, p)| p.commands.iter().cloned().map(move |c| (index, c)))
            .collect()
    }

    pub fn all_pages(&self) -> Vec<(usize, Panel)> {
        self.plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.enabled && p.loaded_for.is_some())
            .flat_map(|(index, p)| p.pages.iter().cloned().map(move |c| (index, c)))
            .collect()
    }

    pub fn all_panels(&self) -> Vec<(usize, Panel)> {
        self.plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.enabled && p.loaded_for.is_some())
            .flat_map(|(index, p)| p.panels.iter().cloned().map(move |c| (index, c)))
            .collect()
    }
}

fn load_library(path: &Path) -> Result<Box<dyn Plugin>, String> {
    let library = unsafe { libloading::Library::new(path) }.map_err(|e| e.to_string())?;
    let abi: libloading::Symbol<sooth_api::AbiFn> =
        unsafe { library.get(sooth_api::ABI_SYMBOL) }.map_err(|_| t("plugins.not_a_plugin").to_string())?;
    let expected = sooth_api::abi_fingerprint();
    let found = abi();
    if found != expected {
        return Err(tf("plugins.abi_mismatch", &[("abi", &sooth_api::abi_description())]));
    }
    let create: libloading::Symbol<sooth_api::CreateFn> =
        unsafe { library.get(sooth_api::CREATE_SYMBOL) }.map_err(|e| e.to_string())?;
    let plugin = create();
    std::mem::forget(library);
    Ok(plugin)
}
