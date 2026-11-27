use std::path::{Path, PathBuf};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use super::{AppEvent, Events};

pub struct VaultWatcher {
    _watcher: RecommendedWatcher,
}

fn ignored(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return true;
    };
    let mut components = rel.components();
    let Some(first) = components.next() else {
        return false;
    };
    let first = first.as_os_str().to_string_lossy();
    if first == ".obsidian" {
        return false;
    }
    rel.components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

impl VaultWatcher {
    pub fn start(root: &Path, events: Events) -> Option<Self> {
        let watch_root = root.to_path_buf();
        let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else {
                return;
            };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                return;
            }
            let paths: Vec<PathBuf> = event.paths.into_iter().filter(|p| !ignored(&watch_root, p)).collect();
            if !paths.is_empty() {
                events.send(AppEvent::FsChanged(paths));
            }
        })
        .ok()?;
        watcher.watch(root, RecursiveMode::Recursive).ok()?;
        Some(Self { _watcher: watcher })
    }
}
