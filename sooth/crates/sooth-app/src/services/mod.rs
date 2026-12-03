pub mod autostart;
pub mod briefing;
pub mod connections;
pub mod format;
pub mod kanban_board;
pub mod legacy_import;
pub mod mcp_http;
pub mod pdf;
pub mod plugin_install;
pub mod recording;
pub mod side_chat;
pub mod storage;
pub mod sync;
pub mod terminal;
pub mod transcription;
#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(not(target_os = "linux"))]
#[path = "tray_none.rs"]
pub mod tray;
pub mod watcher;

use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub enum AppEvent {
    RecordingChanged,
    RecordingSaved(Box<recording::SavedRecording>),
    RecordingDiscarded {
        seconds: i64,
    },
    RecordingError(String),
    Transcribed {
        audio: String,
        text: String,
    },
    TranscriptionFailed {
        audio: String,
        error: String,
    },
    TranscriptionProgress,
    Peaks {
        key: String,
        result: Result<Vec<f32>, String>,
    },
    Image {
        key: String,
        image: Option<egui::ColorImage>,
    },
    FsChanged(Vec<PathBuf>),
    VaultScanned {
        root: PathBuf,
        result: Box<sooth_vault::ScanResult>,
    },
    VaultRescanned {
        root: PathBuf,
        result: Box<sooth_vault::ScanResult>,
    },
    Sync(sync::SyncOutcome),
    Cloned(Result<PathBuf, String>),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    ShowWindow,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    ToggleRecording,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Quit,
}

#[derive(Clone)]
pub struct Events {
    sender: Sender<AppEvent>,
    ctx: egui::Context,
}

impl Events {
    pub fn new(sender: Sender<AppEvent>, ctx: egui::Context) -> Self {
        Self { sender, ctx }
    }

    pub fn send(&self, event: AppEvent) {
        let _ = self.sender.send(event);
        self.ctx.request_repaint();
    }
}
