use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::i18n::t;

mod i18n;

pub const LINK_PREFIX: &str = "sooth://recording/";
const SESSION_FILE: &str = "session.json";
pub const TRANSCRIPT_FILE: &str = "transcript.md";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub at_ms: u64,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub at_ms: u64,
    pub file: String,
    pub screen: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub origin: String,
    pub started_at: String,
    pub duration_ms: u64,
    pub audio: Vec<String>,
    pub frames: Vec<Frame>,
    pub markers: Vec<Marker>,
    pub vault: Option<String>,
    pub note: Option<String>,
    pub transcript: Option<String>,
    pub transcribed_at: Option<String>,
    pub card: Option<String>,
    pub card_id: Option<String>,
    pub board: Option<String>,
    pub project: Option<String>,
    pub source: Option<String>,
}

fn data_home() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(appdata);
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn root() -> PathBuf {
    if let Some(custom) = std::env::var_os("SOOTH_RECORDINGS_DIR") {
        return PathBuf::from(custom);
    }
    data_home().join("sooth").join("recordings")
}

pub fn dir(id: &str) -> PathBuf {
    root().join(id)
}

pub fn new_id(started: DateTime<Local>) -> String {
    let base = started.format("%Y%m%d-%H%M%S").to_string();
    let mut candidate = base.clone();
    let mut counter = 2;
    while dir(&candidate).exists() {
        candidate = format!("{base}-{counter}");
        counter += 1;
    }
    candidate
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Session {
    pub fn new(id: &str, origin: &str, started: DateTime<Local>) -> Self {
        Self {
            id: id.to_string(),
            origin: origin.to_string(),
            started_at: started.to_rfc3339(),
            ..Default::default()
        }
    }

    pub fn started(&self) -> Option<DateTime<Local>> {
        DateTime::parse_from_rfc3339(&self.started_at)
            .ok()
            .map(|d| d.with_timezone(&Local))
    }

    pub fn dir(&self) -> PathBuf {
        dir(&self.id)
    }

    pub fn resolve(&self, file: &str) -> PathBuf {
        let path = Path::new(file);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.dir().join(path)
        }
    }

    pub fn audio_paths(&self) -> Vec<PathBuf> {
        self.audio.iter().map(|a| self.resolve(a)).collect()
    }

    pub fn main_audio(&self) -> Option<PathBuf> {
        self.audio_paths().into_iter().find(|p| p.exists())
    }

    pub fn has_media(&self) -> bool {
        self.main_audio().is_some()
    }

    pub fn frame_path(&self, frame: &Frame) -> PathBuf {
        self.resolve(&frame.file)
    }

    pub fn minutes(&self) -> u64 {
        (self.duration_ms + 30_000) / 60_000
    }

    pub fn duration_text(&self) -> String {
        let seconds = self.duration_ms / 1000;
        if seconds < 60 {
            format!("{seconds} s")
        } else if seconds >= 3600 {
            format!("{}h{:02}", seconds / 3600, (seconds % 3600) / 60)
        } else {
            format!("{} min", self.minutes())
        }
    }

    pub fn label(&self) -> String {
        let when = self
            .started()
            .map(|d| d.format(t("recordings.datetime_format")).to_string())
            .unwrap_or_else(|| self.id.clone());
        let title = if self.title.trim().is_empty() {
            t("recordings.untitled").to_string()
        } else {
            self.title.clone()
        };
        format!("{title} {when} · {}", self.duration_text())
    }

    pub fn link(&self) -> String {
        format!("[{}]({LINK_PREFIX}{})", self.label().replace(['[', ']'], ""), self.id)
    }

    pub fn belongs_to(&self, vault_root: &Path) -> bool {
        match &self.vault {
            Some(v) => {
                let stored = Path::new(v);
                stored == vault_root
                    || matches!(
                        (stored.canonicalize(), vault_root.canonicalize()),
                        (Ok(a), Ok(b)) if a == b
                    )
            }
            None => false,
        }
    }

    pub fn media_bytes(&self) -> u64 {
        let (audio, frames) = self.media_sizes();
        audio + frames
    }

    pub fn media_sizes(&self) -> (u64, u64) {
        let audio: u64 = self
            .audio_paths()
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum();
        let frames: u64 = self
            .frames
            .iter()
            .filter_map(|f| std::fs::metadata(self.frame_path(f)).ok())
            .map(|m| m.len())
            .sum();
        (audio, frames)
    }
}

pub fn save(session: &Session) -> std::io::Result<()> {
    if !valid_id(&session.id) {
        return Err(std::io::Error::other(t("recordings.invalid_id")));
    }
    let dir = session.dir();
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(".session.json.tmp");
    std::fs::write(&temp, serde_json::to_string_pretty(session).unwrap_or_default())?;
    std::fs::rename(temp, dir.join(SESSION_FILE))
}

pub fn load(id: &str) -> Option<Session> {
    if !valid_id(id) {
        return None;
    }
    let text = std::fs::read_to_string(dir(id).join(SESSION_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn list() -> Vec<Session> {
    let mut sessions: Vec<Session> = std::fs::read_dir(root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().to_string();
            load(&id)
        })
        .collect();
    sessions.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    sessions
}

pub fn list_for(vault_root: &Path) -> Vec<Session> {
    list().into_iter().filter(|s| s.belongs_to(vault_root)).collect()
}

pub fn retarget_notes(vault_root: &Path, from: &str, to: &str) -> usize {
    let prefix = format!("{from}/");
    let mut changed = 0;
    for mut session in list_for(vault_root) {
        let Some(note) = session.note.clone() else {
            continue;
        };
        let moved = if note == from {
            to.to_string()
        } else if let Some(rest) = note.strip_prefix(&prefix) {
            format!("{to}/{rest}")
        } else {
            continue;
        };
        session.note = Some(moved);
        if save(&session).is_ok() {
            changed += 1;
        }
    }
    changed
}

pub fn find_source(source: &str) -> Option<Session> {
    list().into_iter().find(|s| s.source.as_deref() == Some(source))
}

pub fn delete(id: &str) -> std::io::Result<()> {
    if !valid_id(id) {
        return Err(std::io::Error::other(t("recordings.invalid_id")));
    }
    let path = dir(id);
    if path.exists() {
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

pub fn trash(id: &str) -> std::io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(std::io::Error::other(t("recordings.invalid_id")));
    }
    let bin = root().join(".trash");
    std::fs::create_dir_all(&bin)?;
    let mut target = bin.join(id);
    let mut counter = 2;
    while target.exists() {
        target = bin.join(format!("{id}-{counter}"));
        counter += 1;
    }
    std::fs::rename(dir(id), &target)?;
    Ok(target)
}

pub fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

pub fn extract_transcript(content: &str, after_line: usize) -> Option<String> {
    let lines: Vec<&str> = content.split('\n').collect();
    let mut index = after_line + 1;
    while index < lines.len() && (lines[index].trim().is_empty() || lines[index].starts_with("- [")) {
        index += 1;
    }
    if !lines.get(index)?.starts_with("> [!transcript]") {
        return None;
    }
    let body: Vec<&str> = lines[index + 1..]
        .iter()
        .take_while(|l| l.starts_with('>'))
        .map(|l| l.strip_prefix("> ").unwrap_or(l.trim_start_matches('>')))
        .collect();
    let text = body.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn ids_in(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(LINK_PREFIX) {
        let after = &rest[start + LINK_PREFIX.len()..];
        let id: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if valid_id(&id) && !ids.contains(&id) {
            ids.push(id.clone());
        }
        rest = &after[id.len()..];
    }
    ids
}

pub fn id_from_url(url: &str) -> Option<String> {
    let id = url.strip_prefix(LINK_PREFIX)?.trim_end_matches('/');
    valid_id(id).then(|| id.to_string())
}

pub fn transcript_callout(session: &Session, text: &str) -> String {
    let head = format!(
        "> [!transcript]- {} · {}",
        t("recordings.transcript"),
        session
            .started()
            .map(|d| d.format(t("recordings.datetime_format")).to_string())
            .unwrap_or_else(|| session.id.clone())
    );
    std::iter::once(head)
        .chain(text.lines().map(|l| {
            if l.is_empty() {
                ">".to_string()
            } else {
                format!("> {l}")
            }
        }))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn markers_block(markers: &[Marker]) -> String {
    markers
        .iter()
        .map(|m| {
            let seconds = m.at_ms / 1000;
            let stamp = format!("{:02}:{:02}", seconds / 60, seconds % 60);
            if m.label.is_empty() {
                format!("- [{stamp}] ")
            } else {
                format!("- [{stamp}] {}", m.label)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Session {
    pub fn transcript_text(&self) -> Option<String> {
        let file = self.transcript.as_deref()?;
        std::fs::read_to_string(self.resolve(file)).ok()
    }
}

pub fn insert_transcript(content: &str, link_needle: &str, callout: &str) -> String {
    let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
    let Some(link_line) = lines.iter().position(|l| l.contains(link_needle)) else {
        let mut out = content.trim_end_matches('\n').to_string();
        out.push_str("\n\n");
        out.push_str(callout);
        out.push('\n');
        return out;
    };
    let mut after_markers = link_line + 1;
    while after_markers < lines.len() && lines[after_markers].starts_with("- [") {
        after_markers += 1;
    }
    let mut start = after_markers;
    while start < lines.len() && lines[start].trim().is_empty() {
        start += 1;
    }
    let callout_lines = callout.split('\n').map(str::to_string);
    if start < lines.len() && lines[start].starts_with("> [!transcript]") {
        let mut end = start + 1;
        while end < lines.len() && lines[end].starts_with('>') {
            end += 1;
        }
        lines.splice(start..end, callout_lines);
    } else {
        lines.splice(after_markers..after_markers, callout_lines);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    static ROOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn with_root<T>(name: &str, run: impl FnOnce() -> T) -> T {
        let _guard = ROOT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("sooth-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        unsafe { std::env::set_var("SOOTH_RECORDINGS_DIR", &root) };
        let result = run();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn stores_lists_and_links_sessions() {
        with_root("store", || {
            let started = Local.with_ymd_and_hms(2026, 11, 27, 10, 0, 12).unwrap();
            let id = new_id(started);
            assert_eq!(id, "20261127-100012");
            let mut session = Session::new(&id, "manual", started);
            session.duration_ms = 42 * 60_000;
            session.audio = vec!["audio.ogg".into(), "/abs/elsewhere.ogg".into()];
            session.vault = Some("/tmp/cofre".into());
            save(&session).unwrap();
            assert_eq!(new_id(started), "20261127-100012-2");
            let loaded = load(&id).unwrap();
            assert_eq!(loaded, session);
            assert_eq!(loaded.resolve("audio.ogg"), dir(&id).join("audio.ogg"));
            assert_eq!(
                loaded.resolve("/abs/elsewhere.ogg"),
                PathBuf::from("/abs/elsewhere.ogg")
            );
            assert_eq!(list_for(Path::new("/tmp/cofre")).len(), 1);
            assert!(list_for(Path::new("/tmp/outro")).is_empty());
            let link = session.link();
            assert_eq!(
                link,
                "[Recording Nov 27, 2026 10:00 · 42 min](sooth://recording/20261127-100012)"
            );
            assert_eq!(ids_in(&format!("texto {link} e {link}")), vec![id.clone()]);
            assert_eq!(id_from_url("sooth://recording/20261127-100012"), Some(id.clone()));
            delete(&id).unwrap();
            assert!(load(&id).is_none());
        });
    }

    #[test]
    fn follows_notes_that_were_moved() {
        with_root("retarget", || {
            let vault = Path::new("/tmp/cofre-retarget");
            let started = Local.with_ymd_and_hms(2026, 11, 27, 9, 0, 0).unwrap();
            for (id, note) in [
                ("20261127-090000", "Reuniões/2026-11-27 09.00 Reunião.md"),
                ("20261127-100000", "Outra.md"),
            ] {
                let mut session = Session::new(id, "auto", started);
                session.vault = Some(vault.to_string_lossy().to_string());
                session.note = Some(note.into());
                save(&session).unwrap();
            }
            assert_eq!(retarget_notes(vault, "Reuniões", "notas/Reuniões"), 1);
            assert_eq!(
                load("20261127-090000").unwrap().note.as_deref(),
                Some("notas/Reuniões/2026-11-27 09.00 Reunião.md")
            );
            assert_eq!(retarget_notes(vault, "Outra.md", "Pasta/Outra.md"), 1);
            assert_eq!(load("20261127-100000").unwrap().note.as_deref(), Some("Pasta/Outra.md"));
            assert_eq!(retarget_notes(Path::new("/tmp/outro"), "Pasta/Outra.md", "x.md"), 0);
        });
    }

    #[test]
    fn rejects_path_traversal() {
        assert!(!valid_id("../etc"));
        assert!(load("../x").is_none());
        assert!(id_from_url("sooth://recording/../../x").is_none());
    }

    #[test]
    fn formats_transcript_and_markers() {
        let started = Local.with_ymd_and_hms(2026, 11, 27, 10, 0, 0).unwrap();
        let session = Session::new("x", "manual", started);
        let callout = transcript_callout(&session, "[00:01] oi\n\n[00:05] tchau");
        assert_eq!(
            callout,
            "> [!transcript]- Transcript · Nov 27, 2026 10:00\n> [00:01] oi\n>\n> [00:05] tchau"
        );
        let markers = markers_block(&[Marker {
            at_ms: 65_000,
            label: "decisão".into(),
        }]);
        assert_eq!(markers, "- [01:05] decisão");
    }

    #[test]
    fn inserts_and_replaces_transcript_after_link() {
        let note = "# R\n\n[🎙 x](sooth://recording/a)\n- [00:10] m\n\n## Notas\n";
        let first = insert_transcript(note, "sooth://recording/a", "> [!transcript]- T\n> um");
        assert_eq!(
            first,
            "# R\n\n[🎙 x](sooth://recording/a)\n- [00:10] m\n> [!transcript]- T\n> um\n\n## Notas\n"
        );
        let second = insert_transcript(&first, "sooth://recording/a", "> [!transcript]- T\n> dois");
        assert_eq!(second, first.replace("> um", "> dois"));
        let missing = insert_transcript("texto\n", "sooth://recording/b", "> c");
        assert_eq!(missing, "texto\n\n> c\n");
        assert_eq!(extract_transcript(&second, 2).as_deref(), Some("dois"));
        assert_eq!(extract_transcript(note, 2), None);
    }

    #[test]
    fn trashes_instead_of_deleting() {
        with_root("trash", || {
            let started = Local.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
            let session = Session::new("20260102-030405", "auto", started);
            save(&session).unwrap();
            let moved = trash(&session.id).unwrap();
            assert!(moved.join("session.json").exists());
            assert!(list().is_empty());
        });
    }
}
