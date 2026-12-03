use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Frame, Margin, RichText, Sense, Stroke, Ui, pos2};
use sooth_api::theme::{self, Palette};
use sooth_api::{CommandContext, FileEvent, glass, icons};
use sooth_vault::{FileKind, Vault};

use crate::editor::{Mode, NoteTab, Request};
use crate::i18n::{t, tf, tn};
use crate::media::{self, Media};
use crate::plugins::{self, HostAction, PluginManager};
use crate::services::recording::{Destination, Origin, RecordingService, SavedRecording};
use crate::services::sync::{Operation, SyncResult, SyncService};
use crate::services::transcription::{Job, TranscriptionQueue};
use crate::services::tray::TrayHandle;
use crate::services::watcher::VaultWatcher;
use crate::services::{AppEvent, Events};
use crate::settings::{self, AppSettings, WorkspaceState};
use crate::views::graph::GraphState;
use crate::views::{dialogs, palette, sidebar};
use crate::workspace::{Tab, TabKind};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Home {
    Assistant,
    Connections,
    Today,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeftPanel {
    Files,
    Search,
    Bookmarks,
    Tags,
    Git,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RightPanel {
    Assistant,
    Backlinks,
    Outline,
    Graph,
    Plugin(usize, String),
}

pub struct Toast {
    pub message: String,
    pub error: bool,
    pub born: Instant,
}

#[derive(Default)]
pub struct SyncUi {
    pub status: Option<sooth_sync::Status>,
    pub settings: sooth_sync::Settings,
    pub source: Option<sooth_sync::SettingsSource>,
    pub is_repo: bool,
    pub message: String,
    pub last_sync: Option<chrono::DateTime<chrono::Local>>,
    pub last_error: Option<String>,
    pub last_auto: Option<Instant>,
    pub last_pull: Option<Instant>,
    pub last_status: Option<Instant>,
    pub remote_input: String,
    pub conflicts: Vec<String>,
    pub conflicts_announced: bool,
}

pub struct App {
    pub settings: AppSettings,
    pub events: Events,
    rx: Receiver<AppEvent>,
    pub recording: Arc<RecordingService>,
    pub transcription: TranscriptionQueue,
    pub sync: SyncService,
    tray: Option<TrayHandle>,
    pub vault: Option<Vault>,
    pub scanning: Option<PathBuf>,
    pub rescanning: bool,
    pub tab_scroll_target: Option<usize>,
    watcher: Option<VaultWatcher>,
    pub plugins: PluginManager,
    pub media: Media,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub closed: Vec<String>,
    pub actions: Vec<HostAction>,
    pub requests: Vec<Request>,
    pending_fs: HashSet<PathBuf>,
    fs_deadline: Option<Instant>,
    pub toasts: Vec<Toast>,
    pub dark: bool,
    pub left: LeftPanel,
    pub right: RightPanel,
    pub explorer: sidebar::ExplorerState,
    pub search: sidebar::SearchState,
    pub palette: Option<palette::PaletteState>,
    pub dialog: Option<dialogs::Dialog>,
    pub local_graph: GraphState,
    pub sync_ui: SyncUi,
    pub settings_ui: crate::views::settings::SettingsUi,
    pub bookmarks: Vec<serde_json::Value>,
    pub recent: Vec<String>,
    allow_close: bool,
    was_recording: bool,
    _glass: glass::GlassTextures,
    pub logo: Option<egui::TextureHandle>,
    last_state_save: Instant,
    last_live_index: Instant,
    pub last_edit: Option<Instant>,
    pub mcp: crate::services::mcp_http::McpHttp,
    pub home: Option<Home>,
    pub assistant: crate::views::assistant::AssistantState,
    pub connections: crate::views::connections::ConnectionsState,
    pub briefing: crate::services::briefing::Briefing,
    pub briefing_ui: crate::views::briefing::BriefingUi,
    pub review: crate::review::ReviewState,
    pub side_chat: crate::services::side_chat::SideChat,
    pub export: Option<crate::views::export::ExportState>,
    pub recordings_list: crate::views::recordings::RecordingsList,
    pub import: Option<crate::views::import::ImportState>,
}

pub fn now_local() -> chrono::DateTime<chrono::Local> {
    chrono::Local::now()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, icon: Option<image::RgbaImage>) -> Self {
        let ctx = cc.egui_ctx.clone();
        crate::markdown::code::warm_up();
        let settings = AppSettings::load();
        sooth_i18n::apply(&settings.language);
        let dark = match settings.theme.as_str() {
            "dark" => true,
            "light" => false,
            _ => theme::system_prefers_dark(&ctx),
        };
        theme::install_fonts(&ctx, &[]);
        theme::apply(&ctx, dark);
        ctx.options_mut(|o| o.input_options.line_scroll_speed = 72.0);
        let (tx, rx) = channel();
        let events = Events::new(tx, ctx.clone());
        let recording = RecordingService::start(
            settings::data_dir().join("recordings-tmp"),
            settings.audio.clone(),
            events.clone(),
        );
        let transcription = TranscriptionQueue::start(settings.audio.clone(), settings::data_dir(), events.clone());
        let mut plugins = PluginManager::default();
        plugins.discover(&settings.plugin_search_dirs(), &settings.disabled_plugins);
        let mut app = Self {
            tray: TrayHandle::spawn(events.clone()),
            sync: SyncService::new(events.clone()),
            media: Media::new(events.clone()),
            settings_ui: crate::views::settings::SettingsUi::default(),
            events,
            rx,
            recording,
            transcription,
            vault: None,
            scanning: None,
            rescanning: false,
            tab_scroll_target: None,
            watcher: None,
            plugins,
            tabs: Vec::new(),
            active: 0,
            closed: Vec::new(),
            actions: Vec::new(),
            requests: Vec::new(),
            pending_fs: HashSet::new(),
            fs_deadline: None,
            toasts: Vec::new(),
            dark,
            left: LeftPanel::Files,
            right: RightPanel::Backlinks,
            explorer: sidebar::ExplorerState::default(),
            search: sidebar::SearchState::default(),
            palette: None,
            dialog: None,
            local_graph: GraphState::new(true),
            sync_ui: SyncUi::default(),
            bookmarks: Vec::new(),
            recent: Vec::new(),
            allow_close: false,
            was_recording: false,
            _glass: glass::install(&ctx),
            logo: icon.as_ref().map(|icon| {
                let small = image::imageops::resize(icon, 96, 96, image::imageops::FilterType::Lanczos3);
                let image = egui::ColorImage::from_rgba_unmultiplied([96, 96], small.as_raw());
                ctx.load_texture("app-logo", image, egui::TextureOptions::LINEAR)
            }),
            settings,
            last_state_save: Instant::now(),
            last_live_index: Instant::now(),
            last_edit: None,
            mcp: crate::services::mcp_http::McpHttp::default(),
            home: None,
            assistant: Default::default(),
            connections: Default::default(),
            briefing: Default::default(),
            briefing_ui: Default::default(),
            review: Default::default(),
            side_chat: Default::default(),
            export: None,
            recordings_list: Default::default(),
            import: None,
        };
        let requested = std::env::args().nth(1).filter(|a| Path::new(a).is_dir());
        if let Some(path) = requested
            .or_else(|| app.settings.last_vault.clone())
            .filter(|p| Path::new(p).is_dir())
        {
            app.open_vault(PathBuf::from(path));
        }
        if app.tabs.is_empty() {
            app.home = Some(Home::Assistant);
        }
        app
    }

    pub fn notify(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast {
            message: message.into(),
            error: false,
            born: Instant::now(),
        });
    }

    pub fn error(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast {
            message: message.into(),
            error: true,
            born: Instant::now(),
        });
    }

    pub fn sync_mcp(&mut self) {
        let vault = self.vault.as_ref().map(|v| v.root.clone());
        let port = self.settings.mcp_port.clone();
        if let Err(err) = self.mcp.ensure(self.settings.mcp_http, &port, vault.as_deref()) {
            self.error(err);
        }
    }

    pub fn save_settings(&mut self) {
        self.settings.save();
        *self.recording.settings.lock().unwrap_or_else(|e| e.into_inner()) = self.settings.audio.clone();
        self.transcription.set_settings(self.settings.audio.clone());
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, choice: &str) {
        self.settings.theme = choice.to_string();
        self.dark = match choice {
            "dark" => true,
            "light" => false,
            _ => theme::system_prefers_dark(ctx),
        };
        theme::apply(ctx, self.dark);
        self.save_settings();
    }

    pub fn set_language(&mut self, choice: &str) {
        self.settings.language = choice.to_string();
        let language = sooth_i18n::apply(choice);
        self.plugins.set_language(language.code());
        self.save_settings();
    }

    pub fn open_vault(&mut self, root: PathBuf) {
        self.close_vault();
        let root = root.canonicalize().unwrap_or(root);
        settings::migrate_vault(&root);
        let key = root.to_string_lossy().to_string();
        self.settings.remember_vault(&key);
        self.save_settings();
        self.scanning = Some(root.clone());
        let events = self.events.clone();
        std::thread::spawn(move || {
            let result = sooth_vault::scan(&root);
            events.send(AppEvent::VaultScanned {
                root,
                result: Box::new(result),
            });
        });
    }

    pub fn refresh_vault(&mut self) {
        if self.rescanning {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            return;
        };
        self.save_all();
        self.rescanning = true;
        let events = self.events.clone();
        std::thread::spawn(move || {
            let result = sooth_vault::scan(&root);
            events.send(AppEvent::VaultRescanned {
                root,
                result: Box::new(result),
            });
        });
    }

    fn vault_rescanned(&mut self, root: PathBuf, result: sooth_vault::ScanResult) {
        self.rescanning = false;
        let Some(vault) = self.vault.as_mut().filter(|v| v.root == root) else {
            return;
        };
        vault.reload_config();
        vault.apply_scan(result);
        let count = vault.notes.len();
        self.bookmarks = sooth_vault::config::load_bookmarks(&root);
        self.watcher = VaultWatcher::start(&root, self.events.clone());
        self.refresh_git_status();
        self.notify(tn("app.files_refreshed", count as u64, &[]));
    }

    fn vault_ready(&mut self, root: PathBuf, result: sooth_vault::ScanResult) {
        if self.scanning.as_ref() != Some(&root) {
            return;
        }
        self.scanning = None;
        let mut vault = Vault::empty(root.clone());
        vault.apply_scan(result);
        self.bookmarks = sooth_vault::config::load_bookmarks(&root);
        self.watcher = VaultWatcher::start(&root, self.events.clone());
        self.vault = Some(vault);
        self.repair_recording_notes();
        let state = WorkspaceState::load(&root);
        self.explorer.expanded = state.expanded.iter().cloned().collect();
        self.recent = state.recent.clone();
        self.left = match state.left_tab.as_str() {
            "search" => LeftPanel::Search,
            "bookmarks" => LeftPanel::Bookmarks,
            "tags" => LeftPanel::Tags,
            "git" => LeftPanel::Git,
            _ => LeftPanel::Files,
        };
        self.right = match state.right_tab.as_str() {
            "outline" => RightPanel::Outline,
            "graph" => RightPanel::Graph,
            "assistant" => RightPanel::Assistant,
            _ => RightPanel::Backlinks,
        };
        self.with_plugin_context(|plugins, cx| plugins.ensure_loaded(cx));
        for path in &state.tabs {
            if self.vault.as_ref().is_some_and(|v| v.files.contains_key(path)) {
                self.open_path(path, true);
            }
        }
        if !state.tabs.is_empty() {
            self.active = state.active.min(self.tabs.len().saturating_sub(1));
        }
        self.update_destination();
        self.sync_mcp();
        self.load_sync_settings();
        self.refresh_git_status();
        if self.sync_ui.settings.auto_pull_on_boot && self.sync_ui.is_repo {
            self.run_sync(Operation::Pull);
        }
        self.sync_ui.last_auto = Some(Instant::now());
        self.sync_ui.last_pull = Some(Instant::now());
        let name = self.vault.as_ref().map(Vault::name).unwrap_or_default();
        let count = self.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0);
        self.notify(tn("app.vault_opened", count as u64, &[("name", &name)]));
    }

    pub fn close_vault(&mut self) {
        self.save_all();
        self.save_workspace_state();
        self.with_plugin_context(|plugins, cx| plugins.unload_all(cx));
        self.tabs.clear();
        self.active = 0;
        self.vault = None;
        self.watcher = None;
        self.media.clear();
        self.sync_ui = SyncUi::default();
        self.search = sidebar::SearchState::default();
        self.local_graph = GraphState::new(true);
        self.update_destination();
    }

    pub fn save_workspace_state(&mut self) {
        let Some(vault) = &self.vault else {
            return;
        };
        let state = WorkspaceState {
            tabs: self.tabs.iter().filter_map(|t| t.path().map(str::to_string)).collect(),
            active: self.active,
            expanded: self.explorer.expanded.iter().cloned().collect(),
            recent: self.recent.iter().take(30).cloned().collect(),
            left_tab: match self.left {
                LeftPanel::Files => "files",
                LeftPanel::Search => "search",
                LeftPanel::Bookmarks => "bookmarks",
                LeftPanel::Tags => "tags",
                LeftPanel::Git => "git",
            }
            .into(),
            right_tab: match self.right {
                RightPanel::Outline => "outline",
                RightPanel::Graph => "graph",
                RightPanel::Assistant => "assistant",
                _ => "backlinks",
            }
            .into(),
        };
        state.save(&vault.root);
    }

    pub fn with_plugin_context<R>(
        &mut self,
        call: impl FnOnce(&mut PluginManager, &mut plugins::Context<'_>) -> R,
    ) -> Option<R> {
        let vault = self.vault.as_ref()?;
        let active_file = self.tabs.get(self.active).and_then(|t| t.path().map(str::to_string));
        let has_editor = matches!(self.tabs.get(self.active).map(|t| &t.kind), Some(TabKind::Note(_)));
        let mut cx = plugins::Context {
            vault,
            media: &mut self.media,
            actions: &mut self.actions,
            active_file,
            has_editor,
            dark: self.dark,
        };
        Some(call(&mut self.plugins, &mut cx))
    }

    pub fn active_path(&self) -> Option<String> {
        self.tabs.get(self.active).and_then(|t| t.path().map(str::to_string))
    }

    pub fn active_note(&mut self) -> Option<&mut NoteTab> {
        match self.tabs.get_mut(self.active).map(|t| &mut t.kind) {
            Some(TabKind::Note(note)) => Some(note.as_mut()),
            _ => None,
        }
    }

    pub fn update_destination(&self) {
        let mut destination = self.recording.destination.lock().unwrap_or_else(|e| e.into_inner());
        *destination = match &self.vault {
            None => Destination::default(),
            Some(vault) => {
                let active = self.active_path().filter(|p| p.ends_with(".md"));
                Destination {
                    vault_root: Some(vault.root.clone()),
                    active_note: active,
                }
            }
        };
    }

    fn make_tab_kind(&mut self, path: &str) -> TabKind {
        let Some(vault) = &self.vault else {
            return TabKind::Empty;
        };
        if let Some((plugin, handler)) = self.plugins.handler_for(vault, path) {
            let icon = self
                .plugins
                .handler_icon(vault, path)
                .unwrap_or_else(|| icons::PUZZLE_PIECE.to_string());
            let modified = std::fs::metadata(vault.abs(path)).ok().and_then(|m| m.modified().ok());
            let view = self
                .with_plugin_context(|plugins, cx| plugins.open_view(plugin, &handler, path, cx))
                .flatten();
            if let Some(view) = view {
                return TabKind::Plugin {
                    path: path.to_string(),
                    plugin,
                    icon,
                    view: Some(view),
                    modified,
                };
            }
        }
        let Some(vault) = &self.vault else {
            return TabKind::Empty;
        };
        if FileKind::of(path) == FileKind::Note {
            let text = vault.read_text(path).unwrap_or_default();
            let modified = std::fs::metadata(vault.abs(path)).ok().and_then(|m| m.modified().ok());
            return TabKind::Note(Box::new(NoteTab::new(
                path.to_string(),
                text,
                Mode::from_setting(&self.settings.default_mode),
                modified,
            )));
        }
        TabKind::File(path.to_string())
    }

    pub fn open_markdown_view(&mut self, path: &str) {
        let Some(vault) = &self.vault else {
            return;
        };
        let text = vault.read_text(path).unwrap_or_default();
        let modified = std::fs::metadata(vault.abs(path)).ok().and_then(|m| m.modified().ok());
        self.tabs.push(Tab::new(TabKind::Note(Box::new(NoteTab::new(
            path.to_string(),
            text,
            Mode::Source,
            modified,
        )))));
        self.active = self.tabs.len() - 1;
        self.home = None;
    }

    pub fn open_path(&mut self, path: &str, new_tab: bool) {
        self.home = None;
        if let Some(repo) = self.conflict_for(path) {
            self.notify(t("app.file_in_conflict"));
            self.open_conflicts(Some(repo));
            return;
        }
        if self.vault.as_ref().is_none_or(|v| !v.files.contains_key(path)) {
            if let Some(vault) = &mut self.vault {
                vault.refresh(path);
            }
            if self.vault.as_ref().is_none_or(|v| !v.files.contains_key(path)) {
                self.error(tf("app.file_not_found", &[("path", &path)]));
                return;
            }
        }
        self.recent.retain(|r| r != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(50);
        if let Some(index) = self.tabs.iter().position(|t| t.path() == Some(path)) {
            self.active = index;
            self.home = None;
            self.update_destination();
            return;
        }
        let reuse = !new_tab
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| !t.dirty() && !matches!(t.kind, TabKind::Settings | TabKind::Recordings));
        self.save_active();
        let kind = self.make_tab_kind(path);
        if reuse {
            let tab = &mut self.tabs[self.active];
            if let Some(previous) = tab.path().map(str::to_string) {
                tab.back.push(previous);
                tab.forward.clear();
            }
            tab.kind = kind;
        } else {
            let insert_at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
            self.tabs.insert(insert_at, Tab::new(kind));
            self.active = insert_at;
            self.home = None;
        }
        self.update_destination();
    }

    pub fn open_conflicts(&mut self, selected: Option<String>) {
        let existing = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_)));
        match existing {
            Some(index) => {
                self.active = index;
                self.home = None;
                if let TabKind::Conflicts(state) = &mut self.tabs[index].kind
                    && selected.is_some()
                {
                    state.selected = selected;
                }
            }
            None => self.open_special(TabKind::Conflicts(Box::new(
                crate::views::conflicts::ConflictsState::focus(selected),
            ))),
        }
    }

    pub fn conflict_for(&self, vault_path: &str) -> Option<String> {
        if self.sync_ui.conflicts.is_empty() {
            return None;
        }
        let vault = self.vault.as_ref()?;
        let git = sooth_sync::Git::new(&vault.root, &self.sync_ui.settings, sooth_sync::Credentials::default());
        let repo = git.repo_path(vault_path)?;
        self.sync_ui.conflicts.contains(&repo).then_some(repo)
    }

    pub fn open_plugin_page(&mut self, plugin: usize, page: &sooth_api::Panel) {
        self.home = None;
        if let Some(index) = self.tabs.iter().position(
            |t| matches!(&t.kind, TabKind::PluginPage { plugin: p, id, .. } if *p == plugin && id == &page.id),
        ) {
            self.active = index;
            return;
        }
        let insert_at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        let icon = if page.icon.is_empty() {
            icons::PUZZLE_PIECE.to_string()
        } else {
            page.icon.clone()
        };
        self.tabs.insert(
            insert_at,
            Tab::new(TabKind::PluginPage {
                plugin,
                id: page.id.clone(),
                title: page.title.clone(),
                icon,
            }),
        );
        self.active = insert_at;
    }

    pub fn open_special(&mut self, kind: TabKind) {
        self.home = None;
        let matches = |t: &Tab| {
            matches!(
                (&t.kind, &kind),
                (TabKind::Graph(_), TabKind::Graph(_))
                    | (TabKind::Recordings, TabKind::Recordings)
                    | (TabKind::Settings, TabKind::Settings)
                    | (TabKind::Conflicts(_), TabKind::Conflicts(_))
            )
        };
        if let Some(index) = self.tabs.iter().position(matches) {
            self.active = index;
            self.home = None;
            return;
        }
        let insert_at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(insert_at, Tab::new(kind));
        self.active = insert_at;
        self.home = None;
        self.update_destination();
    }

    pub fn navigate(&mut self, forward: bool) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let target = if forward { tab.forward.pop() } else { tab.back.pop() };
        let Some(target) = target else {
            return;
        };
        let current = tab.path().map(str::to_string);
        self.save_active();
        let kind = self.make_tab_kind(&target);
        let tab = &mut self.tabs[self.active];
        if let Some(current) = current {
            if forward {
                tab.back.push(current);
            } else {
                tab.forward.push(current);
            }
        }
        tab.kind = kind;
        self.update_destination();
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.save_tab(index);
        let tab = self.tabs.remove(index);
        if let Some(path) = tab.path() {
            self.closed.push(path.to_string());
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        } else if index < self.active {
            self.active -= 1;
        }
        self.update_destination();
    }

    pub fn reopen_closed(&mut self) {
        if let Some(path) = self.closed.pop() {
            self.open_path(&path, true);
        }
    }

    pub fn save_active(&mut self) {
        let index = self.active;
        self.save_tab(index);
    }

    pub fn save_all(&mut self) {
        for index in 0..self.tabs.len() {
            self.save_tab(index);
        }
    }

    fn save_tab(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        match &mut tab.kind {
            TabKind::Note(note) => {
                if !note.dirty() {
                    return;
                }
                let Some(vault) = &mut self.vault else {
                    return;
                };
                match vault.write_text(&note.path, &note.text) {
                    Ok(()) => {
                        note.saved = note.text.clone();
                        note.edited_at = None;
                        note.disk_modified = std::fs::metadata(vault.abs(&note.path))
                            .ok()
                            .and_then(|m| m.modified().ok());
                    }
                    Err(err) => {
                        let message = tf("app.save_failed", &[("path", &note.path), ("error", &err)]);
                        self.error(message);
                    }
                }
            }
            TabKind::Plugin { view: Some(_), .. } => {
                let Some(vault) = &self.vault else {
                    return;
                };
                let active_file = tab.path().map(str::to_string);
                let TabKind::Plugin {
                    view: Some(view),
                    modified,
                    path,
                    ..
                } = &mut tab.kind
                else {
                    return;
                };
                if !view.is_dirty() {
                    return;
                }
                let mut cx = plugins::Context {
                    vault,
                    media: &mut self.media,
                    actions: &mut self.actions,
                    active_file,
                    has_editor: false,
                    dark: self.dark,
                };
                let mut bridge = plugins::Bridge {
                    cx: &mut cx,
                    plugin_id: String::new(),
                };
                if let Err(err) = view.save(&mut bridge) {
                    self.actions.push(HostAction::Error(err));
                }
                *modified = std::fs::metadata(vault.abs(path)).ok().and_then(|m| m.modified().ok());
            }
            _ => {}
        }
    }

    fn autosave(&mut self) {
        let due: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match &t.kind {
                TabKind::Note(note)
                    if note.dirty() && note.edited_at.is_none_or(|e| e.elapsed() > Duration::from_millis(900)) =>
                {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        let saved_any = !due.is_empty();
        for index in due {
            self.save_tab(index);
            self.last_edit = Some(Instant::now());
        }
        if saved_any
            && self.sync_ui.is_repo
            && self
                .sync_ui
                .last_status
                .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
        {
            self.refresh_git_status();
        }
        if self.last_live_index.elapsed() > Duration::from_millis(400) {
            self.last_live_index = Instant::now();
            if let (
                Some(vault),
                Some(Tab {
                    kind: TabKind::Note(note),
                    ..
                }),
            ) = (&mut self.vault, self.tabs.get(self.active))
                && note.dirty()
            {
                vault.update_note_content(&note.path, &note.text);
            }
        }
    }

    pub fn create_note(&mut self, folder: Option<String>, name: Option<String>, open: bool) -> Option<String> {
        let from = self.active_path();
        let vault = self.vault.as_mut()?;
        let folder = folder.unwrap_or_else(|| vault.new_note_folder(from.as_deref()));
        let name = name.unwrap_or_else(|| t("content.untitled").to_string());
        let (folder, stem) = match name.rsplit_once('/') {
            Some((sub, stem)) => (sooth_vault::join(&folder, sub), stem.to_string()),
            None => (folder, name),
        };
        match vault.create_note(&folder, &stem, "") {
            Ok(path) => {
                if open {
                    self.open_path(&path, false);
                    if let Some(TabKind::Note(note)) = self.tabs.get_mut(self.active).map(|t| &mut t.kind) {
                        note.mode = Mode::Source;
                        if stem == t("content.untitled") {
                            note.title_edit = Some(stem.clone());
                        }
                        note.focus_editor = true;
                    }
                }
                self.dispatch_file_event(FileEvent::Created(PathBuf::from(&path)));
                Some(path)
            }
            Err(err) => {
                self.error(err.to_string());
                None
            }
        }
    }

    pub fn meetings_folder(&self) -> String {
        match &self.vault {
            Some(vault)
                if crate::settings::DEFAULT_MEETINGS_FOLDERS
                    .contains(&self.settings.audio.meetings_folder.as_str()) =>
            {
                sooth_vault::config::under_sync_base(&vault.root, &self.settings.audio.meetings_folder)
            }
            _ => sooth_vault::normalize(&self.settings.audio.meetings_folder),
        }
    }

    pub fn repair_recording_notes(&mut self) {
        let Some(vault) = &self.vault else {
            return;
        };
        let root = vault.root.clone();
        let mut repaired = 0;
        for mut session in sooth_recordings::list_for(&root) {
            let Some(note) = session.note.clone() else {
                continue;
            };
            if vault.files.contains_key(&note) {
                continue;
            }
            let stem = sooth_vault::stem_of(&note);
            let Some(found) = vault
                .resolve(stem, "")
                .filter(|found| found.ends_with(".md") && sooth_vault::stem_of(found) == stem)
            else {
                continue;
            };
            session.note = Some(found);
            if sooth_recordings::save(&session).is_ok() {
                repaired += 1;
            }
        }
        if repaired > 0 {
            self.recordings_list.invalidate();
            self.media.forget_sessions();
        }
    }

    pub fn ask_organize_dated_notes(&mut self) {
        let Some(vault) = &self.vault else {
            return;
        };
        let plan = vault.organize_plan(&self.meetings_folder());
        if plan.is_empty() {
            self.notify(t("app.dated_notes_already_organized"));
            return;
        }
        self.dialog = Some(dialogs::Dialog::OrganizeNotes(plan));
    }

    pub fn organize_dated_notes(&mut self, plan: Vec<(String, String)>) {
        let total = plan.len();
        let mut moved = 0;
        for (from, to) in plan {
            self.rename(&from, &to);
            if self.vault.as_ref().is_some_and(|v| v.files.contains_key(&to)) {
                moved += 1;
            }
        }
        if moved == total {
            self.notify(tn("app.dated_notes_organized", moved as u64, &[]));
        } else {
            self.error(tf(
                "app.dated_notes_partially_organized",
                &[("moved", &moved), ("total", &total)],
            ));
        }
    }

    pub fn open_daily(&mut self, date: chrono::NaiveDate) {
        let Some(vault) = &mut self.vault else {
            return;
        };
        let path = vault.daily_note_path(date);
        if !vault.files.contains_key(&path) {
            let template_path = vault.daily.template.trim().to_string();
            let template = if template_path.is_empty() {
                String::new()
            } else {
                let rel = vault
                    .resolve(&template_path, "")
                    .unwrap_or_else(|| format!("{}.md", sooth_vault::normalize(&template_path)));
                vault.read_text(&rel).unwrap_or_default()
            };
            let title = sooth_vault::stem_of(&path).to_string();
            let content = vault.apply_template(&template, &title);
            vault.remember_daily_config();
            if let Err(err) = vault.write_text(&path, &content) {
                self.error(err.to_string());
                return;
            }
        }
        self.open_path(&path, false);
    }

    pub fn follow_link(&mut self, link: &str, from: &str, new_tab: bool) {
        let (target, subpath, _) = sooth_vault::parse::parse_link_target(link);
        let Some(vault) = &self.vault else {
            return;
        };
        let resolved = if target.is_empty() {
            Some(from.to_string())
        } else {
            vault.resolve(&target, from)
        };
        let path = match resolved {
            Some(path) => path,
            None => {
                let folder = vault.new_note_folder(Some(from));
                let clean = target.strip_suffix(".md").unwrap_or(&target).to_string();
                let (folder, stem) = match clean.rsplit_once('/') {
                    Some((sub, stem)) => (sooth_vault::join(&folder, sub), stem.to_string()),
                    None => (folder, clean),
                };
                if matches!(
                    FileKind::of(&target),
                    FileKind::Image | FileKind::Audio | FileKind::Video | FileKind::Pdf | FileKind::Canvas
                ) {
                    self.error(tf("app.file_not_found", &[("path", &target)]));
                    return;
                }
                let Some(vault) = &mut self.vault else {
                    return;
                };
                match vault.create_note(&folder, &stem, "") {
                    Ok(path) => {
                        self.notify(tf("app.note_created", &[("name", &stem)]));
                        path
                    }
                    Err(err) => {
                        self.error(err.to_string());
                        return;
                    }
                }
            }
        };
        self.open_path(&path, new_tab);
        if !subpath.is_empty()
            && let Some(vault) = &self.vault
            && let Some(note) = vault.notes.get(&path)
            && let Some(line) = sooth_vault::parse::find_heading_line(&note.meta, &subpath)
            && let Some(TabKind::Note(tab)) = self.tabs.get_mut(self.active).map(|t| &mut t.kind)
        {
            tab.scroll_to_line = Some(line);
        }
    }

    pub fn scroll_to(&mut self, path: &str, line: usize) {
        self.open_path(path, false);
        if let Some(TabKind::Note(tab)) = self.tabs.get_mut(self.active).map(|t| &mut t.kind) {
            tab.scroll_to_line = Some(line);
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        self.save_all();
        let Some(vault) = &mut self.vault else {
            return;
        };
        match vault.rename(from, to) {
            Ok(modified) => {
                let to = sooth_vault::normalize(to);
                if sooth_recordings::retarget_notes(&vault.root, from, &to) > 0 {
                    self.recordings_list.invalidate();
                    self.media.forget_sessions();
                }
                let prefix = format!("{from}/");
                for tab in &mut self.tabs {
                    let Some(path) = tab.path().map(str::to_string) else {
                        continue;
                    };
                    let new_path = if path == from {
                        Some(to.clone())
                    } else {
                        path.strip_prefix(&prefix).map(|rest| format!("{to}/{rest}"))
                    };
                    match &mut tab.kind {
                        TabKind::Note(note) => {
                            if let Some(new_path) = new_path {
                                note.path = new_path;
                            }
                            if modified.contains(&note.path) {
                                let text = vault.read_text(&note.path).unwrap_or_default();
                                let stamp = std::fs::metadata(vault.abs(&note.path))
                                    .ok()
                                    .and_then(|m| m.modified().ok());
                                note.reload(text, stamp);
                            }
                        }
                        TabKind::Plugin { path, view, .. } => {
                            if let Some(new_path) = new_path {
                                *path = new_path.clone();
                                if let Some(view) = view {
                                    view.set_path(PathBuf::from(new_path));
                                }
                            }
                        }
                        TabKind::File(path) => {
                            if let Some(new_path) = new_path {
                                *path = new_path;
                            }
                        }
                        _ => {}
                    }
                }
                let mut changed_bookmarks = false;
                for bookmark in &mut self.bookmarks {
                    if let Some(serde_json::Value::String(path)) = bookmark.get_mut("path") {
                        if path == from {
                            *path = to.clone();
                            changed_bookmarks = true;
                        } else if let Some(rest) = path.strip_prefix(&prefix) {
                            *path = format!("{to}/{rest}");
                            changed_bookmarks = true;
                        }
                    }
                }
                if changed_bookmarks {
                    let _ = sooth_vault::config::save_bookmarks(&vault.root, &self.bookmarks);
                }
                if self.explorer.expanded.remove(from) {
                    self.explorer.expanded.insert(to.clone());
                }
                self.dispatch_file_event(FileEvent::Renamed {
                    from: PathBuf::from(from),
                    to: PathBuf::from(&to),
                });
                if !modified.is_empty() {
                    self.notify(tn("app.links_updated", modified.len() as u64, &[]));
                }
                self.update_destination();
            }
            Err(err) => self.error(err.to_string()),
        }
    }

    pub fn delete(&mut self, path: &str) {
        let Some(vault) = &mut self.vault else {
            return;
        };
        match vault.delete(path) {
            Ok(()) => {
                let prefix = format!("{path}/");
                let mut index = 0;
                while index < self.tabs.len() {
                    let matches = self.tabs[index]
                        .path()
                        .is_some_and(|p| p == path || p.starts_with(&prefix));
                    if matches {
                        self.tabs.remove(index);
                        if self.active >= index && self.active > 0 {
                            self.active -= 1;
                        }
                    } else {
                        index += 1;
                    }
                }
                self.dispatch_file_event(FileEvent::Deleted(PathBuf::from(path)));
                self.notify(tf("app.moved_to_trash", &[("name", &sooth_vault::name_of(path))]));
                self.update_destination();
            }
            Err(err) => self.error(err.to_string()),
        }
    }

    pub fn toggle_bookmark(&mut self, path: &str) {
        let Some(vault) = &self.vault else {
            return;
        };
        let existing = self.bookmarks.iter().position(|b| {
            b.get("type").and_then(|t| t.as_str()) == Some("file")
                && b.get("path").and_then(|p| p.as_str()) == Some(path)
        });
        match existing {
            Some(index) => {
                self.bookmarks.remove(index);
            }
            None => {
                let bookmark = sooth_vault::config::Bookmark::File {
                    path: path.to_string(),
                    subpath: None,
                    title: None,
                    ctime: None,
                };
                self.bookmarks.push(bookmark.to_value());
            }
        }
        if let Err(err) = sooth_vault::config::save_bookmarks(&vault.root, &self.bookmarks) {
            self.error(err.to_string());
        } else if existing.is_some() {
            self.notify(t("app.bookmark_removed"));
        } else {
            self.notify(t("app.bookmark_added"));
        }
    }

    pub fn is_bookmarked(&self, path: &str) -> bool {
        self.bookmarks
            .iter()
            .any(|b| b.get("path").and_then(|p| p.as_str()) == Some(path))
    }

    pub fn dispatch_file_event(&mut self, event: FileEvent) {
        self.with_plugin_context(|plugins, cx| plugins.file_event(&event, cx));
    }

    pub fn run_command(&mut self, plugin: usize, id: &str, context: CommandContext) {
        self.with_plugin_context(|plugins, cx| plugins.run_command(plugin, id, &context, cx));
    }

    fn insert_into_note(&mut self, note_path: &str, text: &str) {
        if let Some(TabKind::Note(note)) = self
            .tabs
            .iter_mut()
            .map(|t| &mut t.kind)
            .find(|k| matches!(k, TabKind::Note(n) if n.path == note_path))
        {
            note.pending_insert.push(text.to_string());
            return;
        }
        let Some(vault) = &mut self.vault else {
            return;
        };
        let mut content = vault.read_text(note_path).unwrap_or_default();
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(text);
        content.push('\n');
        if let Err(err) = vault.write_text(note_path, &content) {
            self.error(err.to_string());
        }
    }

    fn handle_paste_image(&mut self, note: &str, image: &egui::ColorImage) {
        let Some(vault) = &mut self.vault else {
            return;
        };
        let name = format!("Pasted image {}.png", now_local().format("%Y%m%d%H%M%S"));
        let path = vault.attachment_path(&name, note);
        let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        let Some(buffer) = image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, rgba) else {
            return;
        };
        let mut bytes = Vec::new();
        if let Err(err) = buffer.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png) {
            self.error(err.to_string());
            return;
        }
        if let Err(err) = vault.write(&path, &bytes) {
            self.error(err.to_string());
            return;
        }
        let link = vault.make_link(&path, note, "", "", true);
        self.insert_into_note(note, &link);
    }

    fn handle_drop(&mut self, note: &str, files: &[PathBuf]) {
        let Some(vault) = &mut self.vault else {
            return;
        };
        let mut links = Vec::new();
        for file in files {
            let rel = match vault.rel(file) {
                Some(rel) if vault.files.contains_key(&rel) => rel,
                _ => {
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let target = vault.attachment_path(&name, note);
                    match std::fs::read(file)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| vault.write(&target, &bytes).map_err(|e| e.to_string()))
                    {
                        Ok(()) => target,
                        Err(err) => {
                            self.toasts.push(Toast {
                                message: err,
                                error: true,
                                born: Instant::now(),
                            });
                            continue;
                        }
                    }
                }
            };
            let embed = matches!(
                FileKind::of(&rel),
                FileKind::Image | FileKind::Audio | FileKind::Pdf | FileKind::Video
            );
            links.push(vault.make_link(&rel, note, "", "", embed));
        }
        if !links.is_empty() {
            self.insert_into_note(note, &links.join("\n"));
        }
    }

    fn process_requests(&mut self) {
        for request in std::mem::take(&mut self.requests) {
            match request {
                Request::Rename { from, to } => self.rename(&from, &to),
                Request::PasteImage { note, image } => self.handle_paste_image(&note, &image),
                Request::DropFiles { note, files } => self.handle_drop(&note, &files),
                Request::Delete(path) => self.dialog = Some(dialogs::Dialog::ConfirmDelete(path)),
                Request::Bookmark(path) => self.toggle_bookmark(&path),
                Request::History(path) => self.open_history(&path),
                Request::ExportPdf(path) => crate::views::export::open(self, &path),
                Request::ToggleReadableWidth => {
                    self.settings.readable_width = !self.settings.readable_width;
                    self.save_settings();
                }
                Request::ToggleSplitSync => {
                    self.settings.split_sync = !self.settings.split_sync;
                    self.save_settings();
                }
                Request::SplitRatio(ratio) => {
                    self.settings.split_ratio = ratio;
                    self.save_settings();
                }
                Request::Reveal(path) => {
                    if let Some(vault) = &self.vault {
                        media::open_external(&vault.abs(sooth_vault::parent_of(&path)));
                    }
                    self.explorer.reveal(&path);
                    self.left = LeftPanel::Files;
                }
            }
        }
    }

    pub fn open_history(&mut self, path: &str) {
        self.tabs.insert(
            (self.active + 1).min(self.tabs.len()),
            Tab::new(TabKind::History {
                path: path.to_string(),
                commits: Vec::new(),
                selected: None,
                preview: None,
            }),
        );
        self.active = (self.active + 1).min(self.tabs.len() - 1);
        self.home = None;
        self.run_sync(Operation::Log {
            path: Some(path.to_string()),
        });
    }

    fn process_actions(&mut self) {
        let actions = std::mem::take(&mut self.actions);
        for action in actions {
            match action {
                HostAction::Open { path, new_tab } => self.open_path(&path, new_tab),
                HostAction::OpenLink { link, from, new_tab } => self.follow_link(&link, &from, new_tab),
                HostAction::InsertAtCursor(text) => {
                    if let Some(note) = self.active_note() {
                        note.pending_insert.push(text);
                    }
                }
                HostAction::Notify(message) => self.notify(message),
                HostAction::Error(message) => self.error(message),
                HostAction::Written(path) => {
                    if let Some(vault) = &mut self.vault {
                        vault.refresh(&path);
                        let stamp = std::fs::metadata(vault.abs(&path)).ok().and_then(|m| m.modified().ok());
                        for tab in &mut self.tabs {
                            if let TabKind::Plugin {
                                path: tab_path,
                                modified,
                                ..
                            } = &mut tab.kind
                                && *tab_path == path
                            {
                                *modified = stamp;
                            }
                        }
                    }
                    self.reload_note_tabs(&[path]);
                }
                HostAction::ToggleTask { path, line } => self.toggle_task(&path, line),
                HostAction::Transcribe(audio) => self.transcribe(&audio),
                HostAction::OpenTag(tag) => {
                    self.search.query = format!("tag:#{tag}");
                    self.search.dirty = true;
                    self.left = LeftPanel::Search;
                    self.settings.left_open = true;
                }
                HostAction::AskAssistant(prompt) => {
                    self.home = Some(Home::Assistant);
                    self.assistant.focus_next = true;
                    match self.assistant.session.as_ref() {
                        Some(session) if self.assistant.pending_paste.is_none() => session.paste(&prompt),
                        _ => self.assistant.pending_paste = Some(prompt),
                    }
                }
                HostAction::OpenUrl(url) => match sooth_recordings::id_from_url(&url) {
                    Some(id) => self.open_recording(&id),
                    None => media::open_url(&url),
                },
                HostAction::ResolveProposal { id, accepted, applied } => {
                    if accepted && !applied {
                        self.approve_proposal(&id);
                    } else if accepted {
                        self.finish_proposal(&id);
                        self.notify(t("app.suggestion_applied"));
                    } else {
                        self.reject_proposal(&id);
                    }
                }
                HostAction::ScrollTo { path, line } => self.scroll_to(&path, line),
            }
        }
    }

    fn toggle_task(&mut self, path: &str, line: usize) {
        for tab in &mut self.tabs {
            if let TabKind::Note(note) = &mut tab.kind
                && note.path == path
            {
                note.toggle_task(line);
                return;
            }
        }
        let Some(vault) = &mut self.vault else {
            return;
        };
        let text = vault.read_text(path).unwrap_or_default();
        let mut temp = NoteTab::new(path.to_string(), text, Mode::Reading, None);
        if temp.toggle_task(line)
            && let Err(err) = vault.write_text(path, &temp.text)
        {
            self.error(err.to_string());
        }
    }

    pub fn transcribe(&mut self, audio: &str) {
        if let Some(id) = sooth_recordings::id_from_url(audio) {
            let Some(path) = sooth_recordings::load(&id).and_then(|s| s.main_audio()) else {
                self.error(t("app.recording_audio_missing"));
                return;
            };
            if self.transcription.enqueue(Job {
                audio: audio.to_string(),
                path,
            }) {
                self.notify(t("app.transcribing_recording"));
            }
            return;
        }
        let Some(vault) = &self.vault else {
            return;
        };
        let path = vault.abs(audio);
        if !media::is_opus(&path) {
            self.error(t("app.only_opus"));
            return;
        }
        if self.transcription.enqueue(Job {
            audio: audio.to_string(),
            path,
        }) {
            self.notify(tf("app.transcribing_file", &[("name", &sooth_vault::name_of(audio))]));
        }
    }

    fn reload_note_tabs(&mut self, paths: &[String]) {
        let Some(vault) = &self.vault else {
            return;
        };
        let mut conflicts = Vec::new();
        for tab in &mut self.tabs {
            let TabKind::Note(note) = &mut tab.kind else {
                continue;
            };
            if !paths.contains(&note.path) {
                continue;
            }
            let abs = vault.abs(&note.path);
            let Ok(bytes) = std::fs::read(&abs) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).to_string();
            let stamp = std::fs::metadata(&abs).ok().and_then(|m| m.modified().ok());
            if text == note.saved {
                note.disk_modified = stamp;
                continue;
            }
            if note.dirty() {
                conflicts.push(note.path.clone());
                note.saved = text;
                note.disk_modified = stamp;
            } else {
                note.reload(text, stamp);
            }
        }
        for path in conflicts {
            self.error(tf("app.changed_outside", &[("name", &sooth_vault::name_of(&path))]));
        }
    }

    fn process_fs(&mut self) {
        let Some(deadline) = self.fs_deadline else {
            return;
        };
        if Instant::now() < deadline {
            return;
        }
        self.fs_deadline = None;
        let paths: Vec<PathBuf> = self.pending_fs.drain().collect();
        let Some(vault) = &mut self.vault else {
            return;
        };
        let mut changed_notes = Vec::new();
        let mut events = Vec::new();
        let mut rels: Vec<String> = paths.iter().filter_map(|p| vault.rel(p)).collect();
        rels.sort();
        rels.dedup();
        let config_changed = rels
            .iter()
            .any(|rel| rel.starts_with(".obsidian/") || rel == ".obsidian");
        rels.retain(|rel| !rel.is_empty() && !sooth_vault::is_hidden(rel));
        let existed: Vec<bool> = rels
            .iter()
            .map(|rel| vault.files.contains_key(rel) || vault.folders.contains(rel))
            .collect();
        let changes = vault.refresh_many(&rels);
        for ((rel, existed), changed) in rels.into_iter().zip(existed).zip(changes) {
            let exists = vault.files.contains_key(&rel) || vault.folders.contains(&rel);
            if changed {
                let path = PathBuf::from(&rel);
                events.push(match (existed, exists) {
                    (false, true) => FileEvent::Created(path),
                    (true, false) => FileEvent::Deleted(path),
                    _ => FileEvent::Modified(path),
                });
                changed_notes.push(rel);
            }
        }
        if config_changed {
            vault.reload_config();
            self.bookmarks = sooth_vault::config::load_bookmarks(&vault.root);
        }
        self.reload_note_tabs(&changed_notes);
        let Some(vault) = &self.vault else {
            return;
        };
        for tab in &mut self.tabs {
            let active_file = tab.path().map(str::to_string);
            if let TabKind::Plugin {
                path,
                view: Some(view),
                modified,
                ..
            } = &mut tab.kind
                && changed_notes.contains(path)
            {
                let stamp = std::fs::metadata(vault.abs(path)).ok().and_then(|m| m.modified().ok());
                if stamp != *modified && stamp.is_some() {
                    *modified = stamp;
                    let mut cx = plugins::Context {
                        vault,
                        media: &mut self.media,
                        actions: &mut self.actions,
                        active_file,
                        has_editor: false,
                        dark: self.dark,
                    };
                    let mut bridge = plugins::Bridge {
                        cx: &mut cx,
                        plugin_id: String::new(),
                    };
                    view.file_changed(&mut bridge);
                }
            }
        }
        for event in events {
            self.dispatch_file_event(event);
        }
    }

    fn handle_recording_saved(&mut self, saved: SavedRecording) {
        let meetings_folder = self.meetings_folder();
        let Some(vault) = &mut self.vault else {
            return;
        };
        if vault.root != saved.vault_root {
            return;
        }
        let mut session = saved.session;
        if let Some(active) = sooth_time::active(&vault.root) {
            if session.title.trim().is_empty() {
                session.title = active.title.clone();
            }
            session.card = Some(active.title);
            session.card_id = Some(active.card);
            session.board = Some(active.board);
            session.project = active.project;
        }
        let markers = sooth_recordings::markers_block(&session.markers);
        let target = match (saved.origin, &saved.target_note) {
            (Origin::Manual, Some(note)) if vault.files.contains_key(note) => Some(note.clone()),
            _ => None,
        };
        let note_path = match target {
            Some(note) => {
                let mut insert = session.link();
                if !markers.is_empty() {
                    insert.push('\n');
                    insert.push_str(&markers);
                }
                self.insert_into_note(&note, &insert);
                note
            }
            None => {
                let folder = sooth_vault::dated_folder(&meetings_folder, saved.started_at.date_naive());
                let kind = if saved.origin == Origin::Auto {
                    t("content.meeting")
                } else {
                    t("content.recording")
                };
                let stem = format!("{} {kind}", saved.started_at.format("%Y-%m-%d %H.%M"));
                let card = session
                    .card
                    .as_ref()
                    .map(|c| format!("card: \"{}\"\n", c.replace('"', "'")))
                    .unwrap_or_default();
                let mut content = format!(
                    "---\ntags: [{}]\n{}: {}\n{}: {}\n{}: {}\n{card}---\n# {kind} {}\n\n{}\n",
                    if saved.origin == Origin::Auto {
                        t("content.tag_meeting")
                    } else {
                        t("content.tag_recording")
                    },
                    t("content.key_date"),
                    saved.started_at.format("%Y-%m-%d %H:%M"),
                    t("content.key_duration"),
                    session.duration_text(),
                    t("content.key_recording"),
                    session.id,
                    saved.started_at.format(t("content.heading_datetime_format")),
                    session.link(),
                );
                if !markers.is_empty() {
                    content.push_str(&format!("\n## {}\n", t("content.markers")));
                    content.push_str(&markers);
                    content.push('\n');
                }
                content.push_str(&format!("\n## {}\n\n", t("content.notes")));
                match vault.create_note(&folder, &stem, &content) {
                    Ok(path) => path,
                    Err(err) => {
                        self.error(err.to_string());
                        return;
                    }
                }
            }
        };
        session.note = Some(note_path.clone());
        if let Err(err) = sooth_recordings::save(&session) {
            self.error(tf("app.recording_update_failed", &[("error", &err)]));
        }
        self.invalidate_sessions();
        self.notify(tf(
            "app.recording_saved",
            &[
                ("duration", &session.duration_text()),
                ("note", &sooth_vault::stem_of(&note_path)),
            ],
        ));
        if !self.tabs.iter().any(|t| t.path() == Some(note_path.as_str())) {
            let kind = self.make_tab_kind(&note_path);
            self.tabs.push(Tab::new(kind));
        }
        if self.settings.audio.auto_transcribe {
            self.transcribe(&format!("{}{}", sooth_recordings::LINK_PREFIX, session.id));
        }
    }

    fn notes_linking(&self, id: &str) -> Vec<String> {
        let Some(vault) = &self.vault else {
            return Vec::new();
        };
        let needle = format!("{}{id}", sooth_recordings::LINK_PREFIX);
        let mut notes: Vec<String> = vault
            .notes
            .iter()
            .filter(|(_, n)| n.content.contains(&needle))
            .map(|(path, _)| path.clone())
            .collect();
        for tab in &self.tabs {
            if let TabKind::Note(note) = &tab.kind
                && note.text.contains(&needle)
                && !notes.contains(&note.path)
            {
                notes.push(note.path.clone());
            }
        }
        notes.sort();
        notes
    }

    fn handle_session_transcribed(&mut self, id: &str, text: &str) {
        let Some(mut session) = sooth_recordings::load(id) else {
            self.error(tf("app.recording_not_found", &[("id", &id)]));
            return;
        };
        if let Err(err) = std::fs::write(session.dir().join(sooth_recordings::TRANSCRIPT_FILE), text) {
            self.error(tf("app.transcript_save_failed", &[("error", &err)]));
        }
        session.transcript = Some(sooth_recordings::TRANSCRIPT_FILE.to_string());
        session.transcribed_at = Some(now_local().to_rfc3339());
        let _ = sooth_recordings::save(&session);
        self.invalidate_sessions();
        let callout = sooth_recordings::transcript_callout(&session, text);
        let needle = format!("{}{id}", sooth_recordings::LINK_PREFIX);
        let mut notes = self.notes_linking(id);
        if let Some(note) = session.note.clone()
            && notes.contains(&note)
        {
            notes.retain(|n| n != &note);
            notes.insert(0, note);
        }
        let Some(note_path) = notes.first().cloned() else {
            self.notify(t("app.transcript_saved_unlinked"));
            return;
        };
        let apply = |content: &str| sooth_recordings::insert_transcript(content, &needle, &callout);
        for tab in &mut self.tabs {
            if let TabKind::Note(note) = &mut tab.kind
                && note.path == note_path
            {
                note.text = apply(&note.text);
                note.edited_at = Some(Instant::now());
                self.notify(tf(
                    "app.transcript_added",
                    &[("note", &sooth_vault::stem_of(&note_path))],
                ));
                return;
            }
        }
        let Some(vault) = &mut self.vault else {
            return;
        };
        let content = vault.read_text(&note_path).unwrap_or_default();
        match vault.write_text(&note_path, &apply(&content)) {
            Ok(()) => self.notify(tf(
                "app.transcript_added",
                &[("note", &sooth_vault::stem_of(&note_path))],
            )),
            Err(err) => self.error(err.to_string()),
        }
    }

    fn handle_transcribed(&mut self, audio: &str, text: &str) {
        if let Some(id) = sooth_recordings::id_from_url(audio) {
            self.handle_session_transcribed(&id, text);
            return;
        }
        let Some(vault) = &self.vault else {
            return;
        };
        let audio_name = sooth_vault::name_of(audio).to_string();
        let callout_head = format!("> [!transcript]- {} · {audio_name}", t("content.transcript"));
        let callout: String = std::iter::once(callout_head.clone())
            .chain(text.lines().map(|l| format!("> {l}")))
            .collect::<Vec<_>>()
            .join("\n");
        let mut sources: Vec<(String, usize)> = vault
            .backlinks_of(audio)
            .iter()
            .filter(|b| b.link.embed)
            .map(|b| (b.source.clone(), b.link.line))
            .collect();
        sources.dedup_by(|a, b| a.0 == b.0);
        if sources.is_empty() {
            let folder = sooth_vault::parent_of(audio).to_string();
            let stem = tf(
                "content.transcript_note",
                &[(
                    "name",
                    &audio_name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&audio_name),
                )],
            );
            let link = vault.make_link(audio, &sooth_vault::join(&folder, &format!("{stem}.md")), "", "", true);
            let content = format!("{link}\n{callout}\n");
            let Some(vault) = &mut self.vault else {
                return;
            };
            match vault.create_note(&folder, &stem, &content) {
                Ok(path) => self.notify(tf("app.transcript_saved_in", &[("note", &sooth_vault::stem_of(&path))])),
                Err(err) => self.error(err.to_string()),
            }
            return;
        }
        let (note_path, line) = sources[0].clone();
        let apply = |content: &str| -> String {
            let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
            let embed_line = lines
                .iter()
                .position(|l| l.contains(&audio_name))
                .unwrap_or(line.min(lines.len().saturating_sub(1)));
            let mut start = embed_line + 1;
            while start < lines.len() && lines[start].trim().is_empty() {
                start += 1;
            }
            if start < lines.len() && lines[start].starts_with("> [!transcript]") && lines[start].contains(&audio_name)
            {
                let mut end = start + 1;
                while end < lines.len() && lines[end].starts_with('>') {
                    end += 1;
                }
                lines.splice(start..end, callout.split('\n').map(str::to_string));
            } else {
                let insert_at = (embed_line + 1).min(lines.len());
                lines.splice(insert_at..insert_at, callout.split('\n').map(str::to_string));
            }
            lines.join("\n")
        };
        for tab in &mut self.tabs {
            if let TabKind::Note(note) = &mut tab.kind
                && note.path == note_path
            {
                note.text = apply(&note.text);
                note.edited_at = Some(Instant::now());
                self.notify(tf(
                    "app.transcript_added",
                    &[("note", &sooth_vault::stem_of(&note_path))],
                ));
                return;
            }
        }
        let Some(vault) = &mut self.vault else {
            return;
        };
        let content = vault.read_text(&note_path).unwrap_or_default();
        match vault.write_text(&note_path, &apply(&content)) {
            Ok(()) => self.notify(tf(
                "app.transcript_added",
                &[("note", &sooth_vault::stem_of(&note_path))],
            )),
            Err(err) => self.error(err.to_string()),
        }
    }

    pub fn load_sync_settings(&mut self) {
        let Some(vault) = &self.vault else {
            return;
        };
        let (settings, source) = sooth_sync::load_settings(&vault.root);
        let git = sooth_sync::Git::new(&vault.root, &settings, sooth_sync::Credentials::default());
        self.sync_ui.is_repo = git.is_repo();
        self.sync_ui.remote_input = git.remote_url().unwrap_or_default();
        self.sync_ui.settings = settings;
        self.sync_ui.source = Some(source);
    }

    pub fn refresh_git_status(&mut self) {
        if self.sync_ui.is_repo {
            self.sync_ui.last_status = Some(Instant::now());
            self.run_sync(Operation::Status);
        }
    }

    pub fn run_sync(&mut self, operation: Operation) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            return;
        };
        if !matches!(operation, Operation::Status | Operation::Log { .. }) {
            self.save_all();
        }
        if !self.sync.run(
            root,
            self.sync_ui.settings.clone(),
            self.settings.github_token.clone(),
            operation,
        ) {
            self.notify(t("app.sync_in_progress"));
        }
    }

    fn handle_sync(&mut self, outcome: crate::services::sync::SyncOutcome) {
        if self.vault.as_ref().is_none_or(|v| v.root != outcome.vault_root) {
            return;
        }
        let manual = !matches!(
            outcome.operation,
            Operation::Sync { auto: true, .. } | Operation::Status | Operation::Log { .. }
        );
        match outcome.result {
            Err(err) => {
                self.sync_ui.last_error = Some(err.clone());
                if !matches!(outcome.operation, Operation::Status) {
                    self.error(tf("app.git_error", &[("error", &err)]));
                }
            }
            Ok(result) => {
                if !matches!(outcome.operation, Operation::Status | Operation::Log { .. }) {
                    self.sync_ui.last_error = None;
                }
                let mut pulled = Vec::new();
                match result {
                    SyncResult::Status(status) => {
                        self.sync_ui.conflicts = status.conflicts().iter().map(|c| c.path.clone()).collect();
                        let announce = !self.sync_ui.conflicts.is_empty() && !self.sync_ui.conflicts_announced;
                        self.sync_ui.status = Some(status);
                        if announce {
                            self.sync_ui.conflicts_announced = true;
                            self.notify(t("app.sync_conflicts_pending"));
                            self.open_conflicts(None);
                        }
                    }
                    SyncResult::Synced(report) => {
                        self.sync_ui.last_sync = Some(now_local());
                        pulled = report.pulled.clone();
                        self.sync_ui.conflicts = report.conflicts.clone();
                        if !report.conflicts.is_empty() {
                            self.error(tn("app.sync_conflicts", report.conflicts.len() as u64, &[]));
                            self.open_conflicts(None);
                        } else if manual || report.committed > 0 || !report.pulled.is_empty() {
                            let mut parts = Vec::new();
                            if report.committed > 0 {
                                parts.push(tn("app.sync_part_committed", report.committed as u64, &[]));
                            }
                            if !report.pulled.is_empty() {
                                parts.push(tn("app.sync_part_received", report.pulled.len() as u64, &[]));
                            }
                            if report.pushed {
                                parts.push(t("app.sync_part_pushed").to_string());
                            }
                            if parts.is_empty() {
                                parts.push(t("app.sync_part_nothing_new").into());
                            }
                            self.notify(tf("app.synced", &[("details", &parts.join(" · "))]));
                        }
                        self.sync_ui.message.clear();
                    }
                    SyncResult::Committed(count) => {
                        self.notify(if count == 0 {
                            t("app.nothing_to_commit").to_string()
                        } else {
                            tn("app.committed", count as u64, &[])
                        });
                        self.sync_ui.message.clear();
                    }
                    SyncResult::Pulled { files, conflicts } => {
                        pulled = files.clone();
                        self.sync_ui.conflicts = conflicts.clone();
                        if !conflicts.is_empty() {
                            self.error(tn("app.sync_conflicts", conflicts.len() as u64, &[]));
                            self.open_conflicts(None);
                        } else if manual || !files.is_empty() {
                            self.notify(tn("app.pulled", files.len() as u64, &[]));
                        }
                    }
                    SyncResult::Pushed(done) => self.notify(if done {
                        t("app.push_done")
                    } else {
                        t("app.nothing_to_push")
                    }),
                    SyncResult::Initialized => {
                        self.notify(t("app.repo_created"));
                        self.load_sync_settings();
                    }
                    SyncResult::RemoteSet => {
                        self.notify(t("app.remote_set"));
                        self.load_sync_settings();
                    }
                    SyncResult::Log { path, commits } => {
                        for tab in &mut self.tabs {
                            if let TabKind::History {
                                path: tab_path,
                                commits: list,
                                ..
                            } = &mut tab.kind
                                && Some(tab_path.as_str()) == path.as_deref()
                            {
                                *list = commits.clone();
                            }
                        }
                    }
                    SyncResult::Discarded => self.notify(t("app.change_discarded")),
                    SyncResult::Continued(pushed) => {
                        self.sync_ui.conflicts.clear();
                        self.sync_ui.last_sync = Some(now_local());
                        self.notify(if pushed {
                            t("app.sync_done_pushed")
                        } else {
                            t("app.sync_done")
                        });
                        if let Some(index) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
                            self.close_tab(index);
                        }
                    }
                    SyncResult::Aborted => {
                        self.sync_ui.conflicts.clear();
                        self.notify(t("app.sync_aborted"));
                        if let Some(index) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
                            self.close_tab(index);
                        }
                    }
                }
                if !pulled.is_empty()
                    && let Some(vault) = &self.vault
                {
                    let git =
                        sooth_sync::Git::new(&vault.root, &self.sync_ui.settings, sooth_sync::Credentials::default());
                    for file in pulled {
                        self.pending_fs.insert(vault.abs(&git.vault_path(&file)));
                    }
                    self.fs_deadline = Some(Instant::now());
                }
            }
        }
        if !matches!(outcome.operation, Operation::Status | Operation::Log { .. }) {
            self.refresh_git_status();
        }
    }

    fn sync_timers(&mut self) {
        if !self.sync_ui.is_repo || self.sync.busy() {
            return;
        }
        let settings = self.sync_ui.settings.clone();
        if settings.auto_save_interval > 0.0 {
            let interval = Duration::from_secs_f64(settings.auto_save_interval * 60.0);
            let since = if settings.auto_backup_after_file_change {
                self.last_edit
            } else {
                self.sync_ui.last_auto
            };
            if since.is_some_and(|t| t.elapsed() >= interval) {
                self.sync_ui.last_auto = Some(Instant::now());
                self.last_edit = None;
                self.run_sync(Operation::Sync {
                    message: None,
                    auto: true,
                });
                return;
            }
        }
        if settings.auto_pull_interval > 0.0 {
            let interval = Duration::from_secs_f64(settings.auto_pull_interval * 60.0);
            if self.sync_ui.last_pull.is_some_and(|t| t.elapsed() >= interval) {
                self.sync_ui.last_pull = Some(Instant::now());
                self.run_sync(Operation::Pull);
                return;
            }
        }
        if self.left == LeftPanel::Git
            && self.settings.left_open
            && self
                .sync_ui
                .last_status
                .is_none_or(|t| t.elapsed() > Duration::from_secs(7))
        {
            self.refresh_git_status();
        }
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::RecordingChanged | AppEvent::TranscriptionProgress => {}
                AppEvent::RecordingSaved(saved) => self.handle_recording_saved(*saved),
                AppEvent::RecordingDiscarded { seconds } => {
                    self.notify(tf("app.auto_recording_discarded", &[("seconds", &seconds)]))
                }
                AppEvent::RecordingError(err) => self.error(err),
                AppEvent::Transcribed { audio, text } => self.handle_transcribed(&audio, &text),
                AppEvent::TranscriptionFailed { audio, error } => self.error(tf(
                    "app.transcription_failed",
                    &[("name", &sooth_vault::name_of(&audio)), ("error", &error)],
                )),
                AppEvent::Peaks { key, result } => self.media.peaks_loaded(key, result),
                AppEvent::Image { key, image } => self.media.image_loaded(ctx, key, image),
                AppEvent::FsChanged(paths) => {
                    self.pending_fs.extend(paths);
                    self.fs_deadline = Some(Instant::now() + Duration::from_millis(250));
                }
                AppEvent::VaultScanned { root, result } => self.vault_ready(root, *result),
                AppEvent::VaultRescanned { root, result } => self.vault_rescanned(root, *result),
                AppEvent::Sync(outcome) => self.handle_sync(outcome),
                AppEvent::Cloned(result) => {
                    self.dialog = None;
                    match result {
                        Ok(path) => self.open_vault(path),
                        Err(err) => self.error(tf("app.clone_failed", &[("error", &err)])),
                    }
                }
                AppEvent::ShowWindow => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppEvent::ToggleRecording => {
                    let result = self.recording.toggle();
                    self.recording_action(result);
                }
                AppEvent::Quit => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    pub fn recording_action(&mut self, result: Result<(), String>) {
        if let Err(err) = result {
            self.error(err);
        }
    }

    pub fn add_marker(&mut self) {
        match self.recording.add_marker("") {
            Ok(at) => {
                let seconds = at.as_secs();
                self.notify(tf(
                    "app.marker_added",
                    &[("time", &format!("{:02}:{:02}", seconds / 60, seconds % 60))],
                ));
            }
            Err(err) => self.error(err),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let recording = !self.recording.is_idle();
        if recording != self.was_recording {
            self.was_recording = recording;
            if let Some(tray) = &self.tray {
                tray.set_recording(recording);
            }
        }
        let playing = self.media.poll();
        if let Some(err) = self.media.error.take() {
            self.error(err);
        }
        let busy = recording || playing || self.scanning.is_some();
        ctx.request_repaint_after(if busy {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(900)
        });
        if self.last_state_save.elapsed() > Duration::from_secs(20) {
            self.last_state_save = Instant::now();
            self.save_workspace_state();
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        self.toasts
            .retain(|t| t.born.elapsed() < Duration::from_millis(if t.error { 7000 } else { 3800 }));
        if self.toasts.is_empty() {
            return;
        }
        let palette = Palette::of(ctx);
        let screen = ctx.content_rect();
        let mut y = screen.max.y - 40.0;
        let mut dismiss = None;
        for (index, toast) in self.toasts.iter().enumerate().rev().take(3) {
            let age = toast.born.elapsed().as_secs_f32();
            let life = if toast.error { 7.0 } else { 3.8 };
            let alpha = (age / 0.18).min(1.0).min((life - age) / 0.3).clamp(0.0, 1.0);
            let id = egui::Id::unique("toast").with(index).with(toast.born);
            let area = egui::Area::new(id)
                .order(egui::Order::Tooltip)
                .pivot(Align2::CENTER_BOTTOM)
                .fixed_pos(pos2(screen.center().x, y))
                .show(ctx, |ui| {
                    ui.set_opacity(alpha);
                    let fill = if palette.dark {
                        Color32::from_rgba_unmultiplied(0x3A, 0x3A, 0x3C, 240)
                    } else {
                        Color32::from_rgba_unmultiplied(0x2C, 0x2C, 0x2E, 235)
                    };
                    Frame::new()
                        .fill(fill)
                        .corner_radius(18)
                        .shadow(palette.lift_shadow())
                        .stroke(Stroke::new(1.0, Color32::from_white_alpha(28)))
                        .inner_margin(Margin::symmetric(16, 9))
                        .show(ui, |ui| {
                            ui.set_max_width(560.0);
                            ui.horizontal(|ui| {
                                let (icon, color) = if toast.error {
                                    (icons::WARNING, palette.orange)
                                } else {
                                    (icons::CHECK_CIRCLE, palette.green)
                                };
                                ui.label(RichText::new(icon).font(theme::icon_fill(15.0)).color(color));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&toast.message)
                                            .font(theme::medium(13.0))
                                            .color(Color32::WHITE),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                });
            if area.response.interact(Sense::click()).clicked() {
                dismiss = Some(index);
            }
            y -= area.response.rect.height() + 8.0;
        }
        if let Some(index) = dismiss {
            self.toasts.remove(index);
        }
        ctx.request_repaint_after(Duration::from_millis(60));
    }

    fn plugin_tick(&mut self, ctx: &egui::Context) {
        self.with_plugin_context(|plugins, cx| plugins.tick(ctx, cx));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        theme::warm_fonts(ctx);
        self.handle_events(ctx);
        self.process_fs();
        self.autosave();
        self.sync_timers();
        self.poll(ctx);
        self.plugin_tick(ctx);
        crate::views::briefing::tick(self, ctx);
        self.poll_proposals(false);
        self.side_chat.poll();
        crate::views::export::poll(self);
        crate::views::import::poll(self);
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.settings.keep_in_tray && self.tray.as_ref().is_some_and(TrayHandle::alive) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.save_all();
                self.save_workspace_state();
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::commands::handle_shortcuts(self, &ctx);
        let palette = Palette::of(&ctx);
        glass::wallpaper(ui.painter(), ui.max_rect(), &palette);
        if self.vault.is_none() {
            crate::views::welcome::show(self, ui);
            dialogs::show(self, &ctx);
            self.toasts(&ctx);
            return;
        }
        let shell = ui.max_rect().shrink(6.0);
        ui.painter().add(
            egui::Shadow {
                offset: [0, 4],
                blur: 18,
                spread: 0,
                color: egui::Color32::from_black_alpha(if palette.dark { 110 } else { 16 }),
            }
            .as_shape(shell, 16),
        );
        ui.painter().rect_filled(shell, 16, palette.glass);
        glass::rim(ui.painter(), shell, 16, &palette);
        ui.scope_builder(egui::UiBuilder::new().max_rect(shell.shrink(5.0)), |ui| {
            crate::views::ribbon::show(self, ui);
            if self.settings.left_open {
                sidebar::left(self, ui);
            }
            egui::CentralPanel::no_frame().show(ui, |ui| {
                let card = ui.max_rect();
                glass::card(ui.painter(), card, 12, &palette);
                ui.scope_builder(egui::UiBuilder::new().max_rect(card.shrink(1.0)), |ui| {
                    let wide_view = self.home.is_some()
                        || matches!(
                            self.tabs.get(self.active).map(|t| &t.kind),
                            Some(
                                TabKind::Conflicts(_)
                                    | TabKind::Settings
                                    | TabKind::Graph(_)
                                    | TabKind::Recordings
                                    | TabKind::Recording(_)
                                    | TabKind::PluginPage { .. }
                                    | TabKind::History { .. }
                            )
                        );
                    if self.settings.right_open && card.width() > 860.0 && !wide_view {
                        crate::views::right::show(self, ui);
                    }
                    egui::CentralPanel::no_frame().show(ui, |ui| crate::views::center::show(self, ui));
                });
            });
        });
        palette::show(self, &ctx);
        dialogs::show(self, &ctx);
        crate::views::export::show(self, &ctx);
        crate::views::import::show(self, &ctx);
        self.process_requests();
        self.process_actions();
        self.toasts(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_all();
        self.save_workspace_state();
        self.recording.shutdown();
        self.mcp.stop();
    }
}
