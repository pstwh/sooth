use sooth_api::FileView;
use sooth_api::icons;

use crate::editor::NoteTab;
use crate::i18n::{t, tf};
use crate::views::graph::GraphState;

pub enum TabKind {
    Note(Box<NoteTab>),
    Plugin {
        path: String,
        plugin: usize,
        icon: String,
        view: Option<Box<dyn FileView>>,
        modified: Option<std::time::SystemTime>,
    },
    File(String),
    Graph(Box<GraphState>),
    Recordings,
    Recording(Box<crate::views::recording::RecordingTab>),
    PluginPage {
        plugin: usize,
        id: String,
        title: String,
        icon: String,
    },
    Settings,
    History {
        path: String,
        commits: Vec<sooth_sync::Commit>,
        selected: Option<usize>,
        preview: Option<String>,
    },
    Conflicts(Box<crate::views::conflicts::ConflictsState>),
    Empty,
}

pub struct Tab {
    pub kind: TabKind,
    pub back: Vec<String>,
    pub forward: Vec<String>,
}

impl Tab {
    pub fn new(kind: TabKind) -> Self {
        Self {
            kind,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }

    pub fn path(&self) -> Option<&str> {
        match &self.kind {
            TabKind::Note(note) => Some(&note.path),
            TabKind::Plugin { path, .. } | TabKind::File(path) => Some(path),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match &self.kind {
            TabKind::Note(note) => sooth_vault::stem_of(&note.path).to_string(),
            TabKind::Plugin { path, .. } => {
                let name = sooth_vault::name_of(path);
                name.strip_suffix(".md").unwrap_or(name).to_string()
            }
            TabKind::File(path) => sooth_vault::name_of(path).to_string(),
            TabKind::Graph(_) => t("workspace.graph").into(),
            TabKind::Recordings => t("workspace.recordings").into(),
            TabKind::Recording(tab) => tab.label(),
            TabKind::PluginPage { title, .. } => title.clone(),
            TabKind::Settings => t("workspace.settings").into(),
            TabKind::History { path, .. } => tf("workspace.history", &[("note", &sooth_vault::stem_of(path))]),
            TabKind::Conflicts(_) => t("workspace.conflicts").into(),
            TabKind::Empty => t("workspace.new_tab").into(),
        }
    }

    pub fn icon(&self) -> &str {
        match &self.kind {
            TabKind::Note(_) => icons::FILE_TEXT,
            TabKind::Plugin { icon, .. } => icon,
            TabKind::File(path) => match sooth_vault::FileKind::of(path) {
                sooth_vault::FileKind::Image => icons::IMAGE,
                sooth_vault::FileKind::Audio => icons::FILE_AUDIO,
                sooth_vault::FileKind::Pdf => icons::FILE_PDF,
                _ => icons::FILE,
            },
            TabKind::Graph(_) => icons::GRAPH,
            TabKind::Recordings => icons::WAVEFORM,
            TabKind::Recording(_) => icons::MICROPHONE,
            TabKind::PluginPage { icon, .. } => icon,
            TabKind::Settings => icons::GEAR_SIX,
            TabKind::History { .. } => icons::GIT_COMMIT,
            TabKind::Conflicts(_) => icons::WARNING,
            TabKind::Empty => icons::FILE_DASHED,
        }
    }

    pub fn dirty(&self) -> bool {
        match &self.kind {
            TabKind::Note(note) => note.dirty(),
            TabKind::Plugin { view: Some(view), .. } => view.is_dirty(),
            _ => false,
        }
    }
}
