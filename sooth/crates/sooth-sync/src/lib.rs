use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sooth_vault::moment;

use crate::i18n::{t, tf};

mod i18n;

pub const OBSIDIAN_GIT_ID: &str = "obsidian-git";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncMethod {
    Merge,
    Rebase,
    Reset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub commit_message: String,
    pub auto_commit_message: String,
    pub commit_date_format: String,
    pub auto_save_interval: f64,
    pub auto_push_interval: f64,
    pub auto_pull_interval: f64,
    pub auto_pull_on_boot: bool,
    pub disable_push: bool,
    pub pull_before_push: bool,
    pub sync_method: SyncMethod,
    pub base_path: String,
    pub list_changed_files_in_message_body: bool,
    pub auto_backup_after_file_change: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            commit_message: "vault backup: {{date}}".into(),
            auto_commit_message: "vault backup: {{date}}".into(),
            commit_date_format: "YYYY-MM-DD HH:mm:ss".into(),
            auto_save_interval: 0.0,
            auto_push_interval: 0.0,
            auto_pull_interval: 0.0,
            auto_pull_on_boot: false,
            disable_push: false,
            pull_before_push: true,
            sync_method: SyncMethod::Merge,
            base_path: String::new(),
            list_changed_files_in_message_body: false,
            auto_backup_after_file_change: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSource {
    Sooth,
    ObsidianGit,
    Default,
}

fn sooth_settings_path(vault_root: &Path) -> PathBuf {
    vault_root.join(".sooth").join("sync.json")
}

fn obsidian_settings_path(vault_root: &Path) -> PathBuf {
    vault_root
        .join(".obsidian")
        .join("plugins")
        .join(OBSIDIAN_GIT_ID)
        .join("data.json")
}

pub fn load_settings(vault_root: &Path) -> (Settings, SettingsSource) {
    if let Ok(text) = std::fs::read_to_string(sooth_settings_path(vault_root))
        && let Ok(settings) = serde_json::from_str::<Settings>(&text)
    {
        return (settings, SettingsSource::Sooth);
    }
    if let Ok(text) = std::fs::read_to_string(obsidian_settings_path(vault_root))
        && let Ok(settings) = serde_json::from_str::<Settings>(&text)
    {
        return (settings, SettingsSource::ObsidianGit);
    }
    (Settings::default(), SettingsSource::Default)
}

pub fn save_settings(vault_root: &Path, settings: &Settings) -> std::io::Result<()> {
    let path = sooth_settings_path(vault_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let value = serde_json::to_value(settings).map_err(std::io::Error::other)?;
    std::fs::write(
        path,
        serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?,
    )
}

pub fn write_obsidian_settings(vault_root: &Path, settings: &Settings) -> std::io::Result<()> {
    let path = obsidian_settings_path(vault_root);
    let mut map = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Map<String, Value>>(&t).ok())
        .unwrap_or_default();
    if let Value::Object(ours) = serde_json::to_value(settings).map_err(std::io::Error::other)? {
        for (key, value) in ours {
            map.insert(key, value);
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(&Value::Object(map)).map_err(std::io::Error::other)?,
    )
}

#[derive(Clone, Debug, Default)]
pub struct Credentials {
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub index: char,
    pub worktree: char,
}

impl FileChange {
    pub fn label(&self) -> &'static str {
        if self.conflicted() {
            return "conflito";
        }
        match (self.index, self.worktree) {
            ('?', '?') => "novo",
            ('A', _) => "adicionado",
            ('D', _) | (_, 'D') => "apagado",
            ('R', _) => "renomeado",
            _ => "modificado",
        }
    }

    pub fn conflicted(&self) -> bool {
        matches!(
            (self.index, self.worktree),
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<FileChange>,
    pub remote_url: Option<String>,
    pub in_progress: Option<InProgress>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InProgress {
    Merge,
    Rebase,
}

#[derive(Clone, Debug, Default)]
pub struct ConflictVersions {
    pub base: Option<Vec<u8>>,
    pub ours: Option<Vec<u8>>,
    pub theirs: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Common(String),
    Conflict { ours: String, base: String, theirs: String },
}

pub fn parse_conflicts(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut common = String::new();
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if !line.starts_with("<<<<<<<") {
            common.push_str(line);
            continue;
        }
        let mut ours = String::new();
        let mut base = String::new();
        let mut theirs = String::new();
        let mut section = 0;
        let mut closed = false;
        for inner in lines.by_ref() {
            if inner.starts_with("|||||||") && section == 0 {
                section = 1;
            } else if inner.starts_with("=======") && section < 2 {
                section = 2;
            } else if inner.starts_with(">>>>>>>") && section == 2 {
                closed = true;
                break;
            } else {
                match section {
                    0 => ours.push_str(inner),
                    1 => base.push_str(inner),
                    _ => theirs.push_str(inner),
                }
            }
        }
        if !closed {
            common.push_str(line);
            common.push_str(&ours);
            common.push_str(&theirs);
            continue;
        }
        if !common.is_empty() {
            segments.push(Segment::Common(std::mem::take(&mut common)));
        }
        segments.push(Segment::Conflict { ours, base, theirs });
    }
    if !common.is_empty() {
        segments.push(Segment::Common(common));
    }
    segments
}

impl Status {
    pub fn conflicts(&self) -> Vec<&FileChange> {
        self.changes.iter().filter(|c| c.conflicted()).collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub committed: usize,
    pub pulled: Vec<String>,
    pub pushed: bool,
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
}

#[derive(Clone)]
pub struct Git {
    pub vault_root: PathBuf,
    pub repo_dir: PathBuf,
    pub prefix: String,
    credentials: Credentials,
}

fn git_available() -> bool {
    static AVAILABLE: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut cached = AVAILABLE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((checked, available)) = *cached
        && (available || checked.elapsed() < std::time::Duration::from_secs(10))
    {
        return available;
    }
    let mut probe = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        probe.creation_flags(0x0800_0000);
    }
    let available = probe.arg("--version").output().is_ok_and(|o| o.status.success());
    *cached = Some((std::time::Instant::now(), available));
    available
}

fn error_text(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let text = if stderr.is_empty() { stdout } else { stderr };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("\n")
}

impl Git {
    pub fn new(vault_root: &Path, settings: &Settings, credentials: Credentials) -> Self {
        let base = sooth_vault::normalize(&settings.base_path);
        let repo_dir = if base.is_empty() {
            vault_root.to_path_buf()
        } else {
            vault_root.join(&base)
        };
        Self {
            vault_root: vault_root.to_path_buf(),
            repo_dir,
            prefix: base,
            credentials,
        }
    }

    pub fn available() -> bool {
        git_available()
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.repo_dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("LC_ALL", "C")
            .args(["-c", "core.quotepath=false", "-c", "color.ui=false"]);
        if !self.credentials.token.trim().is_empty() {
            let basic = base64::engine::general_purpose::STANDARD
                .encode(format!("x-access-token:{}", self.credentials.token.trim()));
            command.args([
                "-c".to_string(),
                format!("http.https://github.com/.extraheader=AUTHORIZATION: basic {basic}"),
            ]);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = self
            .command()
            .args(args)
            .output()
            .map_err(|e| tf("sync.git_not_found", &[("error", &e)]))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(error_text(&output))
        }
    }

    fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = self
            .command()
            .args(args)
            .output()
            .map_err(|e| tf("sync.git_not_found", &[("error", &e)]))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(error_text(&output))
        }
    }

    fn git_dir(&self) -> Option<PathBuf> {
        let out = self.run(&["rev-parse", "--git-dir"]).ok()?;
        let path = PathBuf::from(out.trim());
        Some(if path.is_absolute() {
            path
        } else {
            self.repo_dir.join(path)
        })
    }

    pub fn in_progress(&self) -> Option<InProgress> {
        let dir = self.git_dir()?;
        if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
            Some(InProgress::Rebase)
        } else if dir.join("MERGE_HEAD").exists() {
            Some(InProgress::Merge)
        } else {
            None
        }
    }

    pub fn conflict_versions(&self, repo_path: &str) -> ConflictVersions {
        let stage = |n: u8| self.run_bytes(&["show", &format!(":{n}:{repo_path}")]).ok();
        ConflictVersions {
            base: stage(1),
            ours: stage(2),
            theirs: stage(3),
        }
    }

    pub fn merge_text(&self, base: &[u8], ours: &[u8], theirs: &[u8]) -> Result<String, String> {
        let dir = std::env::temp_dir().join(format!(
            "sooth-merge-{}-{}",
            std::process::id(),
            base.len() ^ ours.len()
        ));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let write = |name: &str, data: &[u8]| -> Result<String, String> {
            let path = dir.join(name);
            std::fs::write(&path, data).map_err(|e| e.to_string())?;
            Ok(path.to_string_lossy().to_string())
        };
        let ours_path = write("ours", ours)?;
        let base_path = write("base", base)?;
        let theirs_path = write("theirs", theirs)?;
        let output = self
            .command()
            .args([
                "merge-file",
                "-p",
                "--diff3",
                "-L",
                "local",
                "-L",
                "base",
                "-L",
                "remota",
            ])
            .args([&ours_path, &base_path, &theirs_path])
            .output()
            .map_err(|e| e.to_string());
        let _ = std::fs::remove_dir_all(&dir);
        let output = output?;
        if output.status.code().is_some_and(|c| c >= 0) {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(error_text(&output))
        }
    }

    pub fn resolve(&self, repo_path: &str, content: Option<&[u8]>) -> Result<(), String> {
        match content {
            Some(data) => {
                let target = self.repo_dir.join(repo_path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
                self.run(&["add", "--", repo_path]).map(|_| ())
            }
            None => self
                .run(&["rm", "--quiet", "--ignore-unmatch", "--", repo_path])
                .map(|_| ()),
        }
    }

    pub fn abort(&self) -> Result<(), String> {
        match self.in_progress() {
            Some(InProgress::Rebase) => self.run(&["rebase", "--abort"]).map(|_| ()),
            Some(InProgress::Merge) => self.run(&["merge", "--abort"]).map(|_| ()),
            None => Ok(()),
        }
    }

    pub fn continue_operation(&self, settings: &Settings) -> Result<bool, String> {
        let status = self.status()?;
        if !status.conflicts().is_empty() {
            return Err(t("sync.conflicts_remaining").into());
        }
        match status.in_progress {
            Some(InProgress::Rebase) => {
                let output = self
                    .command()
                    .env("GIT_EDITOR", "true")
                    .args(["rebase", "--continue"])
                    .output()
                    .map_err(|e| e.to_string())?;
                if !output.status.success() {
                    return Err(error_text(&output));
                }
            }
            Some(InProgress::Merge) => {
                self.run(&["commit", "--no-edit", "--no-verify"])?;
            }
            None => {}
        }
        if settings.disable_push {
            return Ok(false);
        }
        self.push()
    }

    pub fn is_repo(&self) -> bool {
        self.repo_dir.is_dir()
            && self
                .run(&["rev-parse", "--is-inside-work-tree"])
                .is_ok_and(|out| out.trim() == "true")
    }

    pub fn init(&self, branch: &str) -> Result<(), String> {
        std::fs::create_dir_all(&self.repo_dir).map_err(|e| e.to_string())?;
        self.run(&["init", "-b", branch])?;
        let gitignore = self.repo_dir.join(".gitignore");
        if !gitignore.exists() {
            let _ = std::fs::write(
                &gitignore,
                ".trash/\n.sooth/cache/\n.obsidian/workspace.json\n.obsidian/workspace-mobile.json\n",
            );
        }
        Ok(())
    }

    pub fn clone_into(url: &str, target: &Path, token: &str) -> Result<(), String> {
        let parent = target.parent().ok_or(t("sync.invalid_destination"))?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let git = Git {
            vault_root: parent.to_path_buf(),
            repo_dir: parent.to_path_buf(),
            prefix: String::new(),
            credentials: Credentials { token: token.into() },
        };
        let target_str = target.to_string_lossy().to_string();
        git.run(&["clone", url, &target_str]).map(|_| ())
    }

    pub fn remote_url(&self) -> Option<String> {
        self.run(&["remote", "get-url", "origin"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_remote(&self, url: &str) -> Result<(), String> {
        if self.remote_url().is_some() {
            self.run(&["remote", "set-url", "origin", url]).map(|_| ())
        } else {
            self.run(&["remote", "add", "origin", url]).map(|_| ())
        }
    }

    pub fn status(&self) -> Result<Status, String> {
        let out = self.run(&["status", "--porcelain=v1", "-b", "-z", "--untracked-files=all"])?;
        let mut status = Status::default();
        let mut entries = out.split('\0').peekable();
        while let Some(entry) = entries.next() {
            if entry.is_empty() {
                continue;
            }
            if let Some(header) = entry.strip_prefix("## ") {
                let (branch_part, tracking) = match header.split_once(" [") {
                    Some((b, t)) => (b, Some(t.trim_end_matches(']'))),
                    None => (header, None),
                };
                match branch_part.split_once("...") {
                    Some((branch, upstream)) => {
                        status.branch = branch.to_string();
                        status.upstream = Some(upstream.to_string());
                    }
                    None => {
                        status.branch = branch_part
                            .trim_start_matches("No commits yet on ")
                            .trim_start_matches("Initial commit on ")
                            .to_string()
                    }
                }
                if let Some(tracking) = tracking {
                    for part in tracking.split(", ") {
                        if let Some(n) = part.strip_prefix("ahead ") {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix("behind ") {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                continue;
            }
            let mut chars = entry.chars();
            let index = chars.next().unwrap_or(' ');
            let worktree = chars.next().unwrap_or(' ');
            let path = entry.get(3..).unwrap_or_default().to_string();
            if index == 'R' || index == 'C' {
                entries.next();
            }
            status.changes.push(FileChange { path, index, worktree });
        }
        status.remote_url = self.remote_url();
        status.in_progress = self.in_progress();
        Ok(status)
    }

    pub fn vault_path(&self, repo_path: &str) -> String {
        sooth_vault::join(&self.prefix, repo_path)
    }

    fn format_message(&self, template: &str, settings: &Settings, changes: &[FileChange]) -> String {
        let date = moment::format(moment::now(), &settings.commit_date_format);
        let host = hostname();
        let files = changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>().join(", ");
        let mut message = template
            .replace("{{date}}", &date)
            .replace("{{hostname}}", &host)
            .replace("{{numFiles}}", &changes.len().to_string())
            .replace("{{files}}", &files);
        if settings.list_changed_files_in_message_body && !changes.is_empty() {
            message.push_str("\n\nAffected files:\n");
            for change in changes {
                message.push_str(&change.path);
                message.push('\n');
            }
        }
        message
    }

    pub fn commit_all(&self, settings: &Settings, message: Option<&str>, auto: bool) -> Result<usize, String> {
        let status = self.status()?;
        if status.changes.is_empty() {
            return Ok(0);
        }
        if !status.conflicts().is_empty() {
            let still_marked: Vec<String> = status
                .conflicts()
                .iter()
                .filter(|c| self.has_conflict_markers(&c.path))
                .map(|c| c.path.clone())
                .collect();
            if !still_marked.is_empty() {
                return Err(tf(
                    "sync.resolve_conflicts_first",
                    &[("files", &still_marked.join(", "))],
                ));
            }
        }
        self.run(&["add", "-A"])?;
        let template = match message {
            Some(m) if !m.trim().is_empty() => m.to_string(),
            _ if auto => settings.auto_commit_message.clone(),
            _ => settings.commit_message.clone(),
        };
        let text = self.format_message(&template, settings, &status.changes);
        self.run(&["commit", "-m", &text, "--no-verify"])?;
        Ok(status.changes.len())
    }

    fn has_conflict_markers(&self, repo_path: &str) -> bool {
        std::fs::read_to_string(self.repo_dir.join(repo_path))
            .map(|text| {
                text.lines()
                    .any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> "))
            })
            .unwrap_or(false)
    }

    fn head(&self) -> Option<String> {
        self.run(&["rev-parse", "HEAD"]).ok().map(|s| s.trim().to_string())
    }

    pub fn pull(&self, settings: &Settings) -> Result<(Vec<String>, Vec<String>), String> {
        if self.remote_url().is_none() {
            return Ok((Vec::new(), Vec::new()));
        }
        let before = self.head();
        self.run(&["fetch", "--prune"])?;
        let status = self.status()?;
        if status.upstream.is_none() {
            let branch = status.branch.clone();
            let remote_branch = format!("origin/{branch}");
            if self.run(&["rev-parse", "--verify", &remote_branch]).is_err() {
                return Ok((Vec::new(), Vec::new()));
            }
            let _ = self.run(&["branch", "--set-upstream-to", &remote_branch]);
        }
        if status.behind == 0 && self.status()?.behind == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        let result = match settings.sync_method {
            SyncMethod::Merge => self.run(&["merge", "--no-edit", "@{u}"]),
            SyncMethod::Rebase => self.run(&["rebase", "@{u}"]),
            SyncMethod::Reset => self.run(&["reset", "--hard", "@{u}"]),
        };
        let conflicts: Vec<String> = self.status()?.conflicts().iter().map(|c| c.path.clone()).collect();
        if let Err(err) = result
            && conflicts.is_empty()
        {
            return Err(err);
        }
        let changed = match (before, self.head()) {
            (Some(before), Some(after)) if before != after => self
                .run(&["diff", "--name-only", &before, &after])
                .map(|out| out.lines().map(str::to_string).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        Ok((changed, conflicts))
    }

    pub fn push(&self) -> Result<bool, String> {
        if self.remote_url().is_none() {
            return Ok(false);
        }
        let status = self.status()?;
        if status.upstream.is_some() && status.ahead == 0 {
            return Ok(false);
        }
        if status.upstream.is_none() {
            let branch = if status.branch.is_empty() {
                "main".to_string()
            } else {
                status.branch
            };
            self.run(&["push", "-u", "origin", &branch])?;
        } else {
            self.run(&["push"])?;
        }
        Ok(true)
    }

    pub fn sync(&self, settings: &Settings, message: Option<&str>, auto: bool) -> Result<SyncReport, String> {
        let mut report = SyncReport {
            committed: self.commit_all(settings, message, auto)?,
            ..Default::default()
        };
        if settings.pull_before_push || settings.disable_push {
            let (pulled, conflicts) = self.pull(settings)?;
            report.pulled = pulled;
            report.conflicts = conflicts;
            if !report.conflicts.is_empty() {
                return Ok(report);
            }
        }
        if !settings.disable_push {
            report.pushed = self.push()?;
        }
        Ok(report)
    }

    pub fn log(&self, repo_path: Option<&str>, limit: usize) -> Result<Vec<Commit>, String> {
        let limit = format!("-{limit}");
        let mut args = vec![
            "log",
            &limit,
            "--date=iso",
            "--pretty=format:%H%x1f%an%x1f%ad%x1f%s%x1e",
        ];
        if let Some(path) = repo_path {
            args.push("--follow");
            args.push("--");
            args.push(path);
        }
        let out = self.run(&args)?;
        Ok(out
            .split('\u{1e}')
            .filter_map(|record| {
                let mut fields = record.trim().split('\u{1f}');
                Some(Commit {
                    hash: fields.next()?.to_string(),
                    author: fields.next()?.to_string(),
                    date: fields.next()?.to_string(),
                    message: fields.next().unwrap_or_default().to_string(),
                })
            })
            .filter(|c| !c.hash.is_empty())
            .collect())
    }

    pub fn show(&self, hash: &str, repo_path: &str) -> Result<String, String> {
        self.run(&["show", &format!("{hash}:{repo_path}")])
    }

    pub fn diff(&self, repo_path: &str) -> Result<String, String> {
        let tracked = self.run(&["diff", "HEAD", "--", repo_path]).unwrap_or_default();
        if !tracked.trim().is_empty() {
            return Ok(tracked);
        }
        let content = std::fs::read_to_string(self.repo_dir.join(repo_path)).unwrap_or_default();
        Ok(content.lines().map(|l| format!("+{l}\n")).collect())
    }

    pub fn discard(&self, change: &FileChange) -> Result<(), String> {
        if change.index == '?' {
            std::fs::remove_file(self.repo_dir.join(&change.path)).map_err(|e| e.to_string())
        } else {
            self.run(&["checkout", "HEAD", "--", &change.path]).map(|_| ())
        }
    }

    pub fn repo_path(&self, vault_rel: &str) -> Option<String> {
        if self.prefix.is_empty() {
            return Some(vault_rel.to_string());
        }
        vault_rel.strip_prefix(&format!("{}/", self.prefix)).map(str::to_string)
    }
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .map(|h| h.trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_conflict_markers() {
        let text = "a\n<<<<<<< local\nmine\n||||||| base\norig\n=======\nyours\n>>>>>>> remota\nz\n";
        let segments = parse_conflicts(text);
        assert_eq!(
            segments,
            vec![
                Segment::Common("a\n".into()),
                Segment::Conflict {
                    ours: "mine\n".into(),
                    base: "orig\n".into(),
                    theirs: "yours\n".into()
                },
                Segment::Common("z\n".into()),
            ]
        );
    }

    #[test]
    fn resolves_real_conflict() {
        if !git_available() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sooth-sync-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "--bare", "-b", "main"]);
        let settings = Settings::default();
        let a_dir = root.join("a");
        let a = Git::new(&a_dir, &settings, Credentials::default());
        a.init("main").unwrap();
        git(&a_dir, &["config", "user.email", "t@t"]);
        git(&a_dir, &["config", "user.name", "t"]);
        a.set_remote(remote.to_str().unwrap()).unwrap();
        std::fs::write(a_dir.join("n.md"), "one\ntwo\nthree\n").unwrap();
        a.sync(&settings, None, false).unwrap();
        let b_dir = root.join("b");
        Git::clone_into(remote.to_str().unwrap(), &b_dir, "").unwrap();
        git(&b_dir, &["config", "user.email", "t@t"]);
        git(&b_dir, &["config", "user.name", "t"]);
        let b = Git::new(&b_dir, &settings, Credentials::default());
        std::fs::write(b_dir.join("n.md"), "one\nTWO from b\nthree\n").unwrap();
        b.sync(&settings, None, false).unwrap();
        std::fs::write(a_dir.join("n.md"), "one\ntwo from a\nthree\n").unwrap();
        let report = a.sync(&settings, None, false).unwrap();
        assert_eq!(report.conflicts, vec!["n.md".to_string()]);
        assert_eq!(a.in_progress(), Some(InProgress::Merge));
        let versions = a.conflict_versions("n.md");
        let merged = a
            .merge_text(
                versions.base.as_deref().unwrap(),
                versions.ours.as_deref().unwrap(),
                versions.theirs.as_deref().unwrap(),
            )
            .unwrap();
        let segments = parse_conflicts(&merged);
        assert!(segments.iter().any(|s| matches!(s, Segment::Conflict { ours, theirs, .. } if ours == "two from a\n" && theirs == "TWO from b\n")));
        a.resolve("n.md", Some(b"one\ntwo from a\nTWO from b\nthree\n"))
            .unwrap();
        assert!(a.continue_operation(&settings).unwrap());
        assert_eq!(a.in_progress(), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git").current_dir(dir).args(args).output().unwrap();
        assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    }

    #[test]
    fn reads_obsidian_git_settings() {
        let root = std::env::temp_dir().join(format!("sooth-sync-settings-{}", std::process::id()));
        let dir = root.join(".obsidian/plugins/obsidian-git");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("data.json"),
            r#"{"commitMessage":"x {{date}}","autoSaveInterval":5,"syncMethod":"rebase","basePath":"notes","lineAuthor":{"show":false}}"#,
        )
        .unwrap();
        let (settings, source) = load_settings(&root);
        assert_eq!(source, SettingsSource::ObsidianGit);
        assert_eq!(settings.auto_save_interval, 5.0);
        assert_eq!(settings.sync_method, SyncMethod::Rebase);
        assert_eq!(settings.base_path, "notes");
        assert!(settings.pull_before_push);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn commit_pull_push_roundtrip() {
        if !git_available() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sooth-sync-roundtrip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "--bare", "-b", "main"]);
        let settings = Settings::default();
        let vault_a = root.join("a");
        let a = Git::new(&vault_a, &settings, Credentials::default());
        a.init("main").unwrap();
        git(&vault_a, &["config", "user.email", "t@t"]);
        git(&vault_a, &["config", "user.name", "t"]);
        a.set_remote(remote.to_str().unwrap()).unwrap();
        std::fs::write(vault_a.join("note.md"), "hello").unwrap();
        let report = a.sync(&settings, None, false).unwrap();
        assert_eq!(report.committed, 2);
        assert!(report.pushed);
        let vault_b = root.join("b");
        Git::clone_into(remote.to_str().unwrap(), &vault_b, "").unwrap();
        git(&vault_b, &["config", "user.email", "t@t"]);
        git(&vault_b, &["config", "user.name", "t"]);
        std::fs::write(vault_b.join("note.md"), "hello from b").unwrap();
        let b = Git::new(&vault_b, &settings, Credentials::default());
        b.sync(&settings, Some("edit"), false).unwrap();
        let report = a.sync(&settings, None, true).unwrap();
        assert_eq!(report.pulled, vec!["note.md".to_string()]);
        assert_eq!(
            std::fs::read_to_string(vault_a.join("note.md")).unwrap(),
            "hello from b"
        );
        let log = a.log(Some("note.md"), 5).unwrap();
        assert_eq!(log.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }
}
