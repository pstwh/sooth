use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sooth_sync::{Commit, Credentials, Git, Settings, Status, SyncReport};

use super::{AppEvent, Events};

#[derive(Clone, Debug)]
pub enum Operation {
    Status,
    Sync { message: Option<String>, auto: bool },
    Commit { message: Option<String> },
    Pull,
    Push,
    Init { remote: String },
    SetRemote(String),
    Log { path: Option<String> },
    Discard(sooth_sync::FileChange),
    Continue,
    Abort,
}

pub enum SyncResult {
    Status(Status),
    Synced(SyncReport),
    Committed(usize),
    Pulled { files: Vec<String>, conflicts: Vec<String> },
    Pushed(bool),
    Initialized,
    RemoteSet,
    Log { path: Option<String>, commits: Vec<Commit> },
    Discarded,
    Continued(bool),
    Aborted,
}

pub struct SyncOutcome {
    pub vault_root: PathBuf,
    pub operation: Operation,
    pub result: Result<SyncResult, String>,
}

#[derive(Clone)]
pub struct SyncService {
    busy: Arc<AtomicBool>,
    events: Events,
}

impl SyncService {
    pub fn new(events: Events) -> Self {
        Self {
            busy: Arc::new(AtomicBool::new(false)),
            events,
        }
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn run(&self, vault_root: PathBuf, settings: Settings, token: String, operation: Operation) -> bool {
        let read_only = matches!(operation, Operation::Status | Operation::Log { .. });
        if !read_only && self.busy.swap(true, Ordering::AcqRel) {
            return false;
        }
        let busy = self.busy.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            let git = Git::new(&vault_root, &settings, Credentials { token });
            let result = match &operation {
                Operation::Status => git.status().map(SyncResult::Status),
                Operation::Sync { message, auto } => {
                    git.sync(&settings, message.as_deref(), *auto).map(SyncResult::Synced)
                }
                Operation::Commit { message } => git
                    .commit_all(&settings, message.as_deref(), false)
                    .map(SyncResult::Committed),
                Operation::Pull => git
                    .pull(&settings)
                    .map(|(files, conflicts)| SyncResult::Pulled { files, conflicts }),
                Operation::Push => git.push().map(SyncResult::Pushed),
                Operation::Init { remote } => git.init("main").and_then(|_| {
                    if remote.trim().is_empty() {
                        Ok(SyncResult::Initialized)
                    } else {
                        git.set_remote(remote.trim()).map(|_| SyncResult::Initialized)
                    }
                }),
                Operation::SetRemote(url) => git.set_remote(url.trim()).map(|_| SyncResult::RemoteSet),
                Operation::Log { path } => git
                    .log(path.as_deref().and_then(|p| git.repo_path(p)).as_deref(), 60)
                    .map(|commits| SyncResult::Log {
                        path: path.clone(),
                        commits,
                    }),
                Operation::Discard(change) => git.discard(change).map(|_| SyncResult::Discarded),
                Operation::Continue => git.continue_operation(&settings).map(SyncResult::Continued),
                Operation::Abort => git.abort().map(|_| SyncResult::Aborted),
            };
            if !read_only {
                busy.store(false, Ordering::Release);
            }
            events.send(AppEvent::Sync(SyncOutcome {
                vault_root,
                operation,
                result,
            }));
        });
        true
    }
}
