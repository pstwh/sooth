use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use rusqlite::{Connection, OpenFlags};
use sooth_recordings::{Frame, Marker, Session};

use crate::i18n::tf;

pub const SOURCE_PREFIX: &str = "legacy:";

#[derive(Clone, Debug, Default)]
pub struct KbRecording {
    pub id: i64,
    pub origin: String,
    pub started: Option<DateTime<Local>>,
    pub duration_ms: u64,
    pub audio: Vec<PathBuf>,
    pub card: Option<String>,
    pub project: Option<String>,
    pub markers: Vec<Marker>,
    pub frames: Vec<(u64, u32, PathBuf, u32, u32)>,
    pub transcript: Option<String>,
}

impl KbRecording {
    pub fn source(&self) -> String {
        format!("{SOURCE_PREFIX}{}", self.id)
    }

    pub fn media_bytes(&self) -> u64 {
        self.audio
            .iter()
            .chain(self.frames.iter().map(|f| &f.2))
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    }

    pub fn audio_available(&self) -> bool {
        self.audio.iter().any(|p| p.exists())
    }
}

#[derive(Clone, Debug, Default)]
pub struct KbCard {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub column: String,
    pub project: Option<String>,
    pub tags: Vec<String>,
    pub archived: bool,
    pub periods: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, Default)]
pub struct KbData {
    pub recordings: Vec<KbRecording>,
    pub cards: Vec<KbCard>,
    pub columns: Vec<String>,
}

const REQUIRED_TABLES: [&str; 3] = ["cards", "activity_periods", "recording_sessions"];

pub fn import_key(source: &str) -> &str {
    source.split_once(':').map_or(source, |(_, rest)| rest)
}

fn looks_like_legacy_db(path: &Path) -> bool {
    let Ok(connection) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    REQUIRED_TABLES.iter().all(|table| has_table(&connection, table))
}

fn databases_in(data: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(data)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .flat_map(|entry| std::fs::read_dir(entry.path()).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "db") && path.is_file())
        .filter(|path| looks_like_legacy_db(path))
        .map(|path| {
            let modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (modified, path)
        })
        .collect();
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    found.into_iter().map(|(_, path)| path).collect()
}

pub fn candidates() -> Vec<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_default();
    databases_in(&data)
}

fn snapshot(db: &Path) -> Result<(PathBuf, Connection), String> {
    if !db.exists() {
        return Err(tf("import.error_missing", &[("path", &db.display())]));
    }
    let dir = std::env::temp_dir().join(format!(
        "sooth-legacy-import-{}-{}",
        std::process::id(),
        Local::now().timestamp_millis()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join("legacy.db");
    std::fs::copy(db, &target).map_err(|e| tf("import.error_copy", &[("error", &e)]))?;
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", db.display()));
        if side.exists() {
            let _ = std::fs::copy(&side, dir.join(format!("legacy.db{suffix}")));
        }
    }
    let connection = Connection::open_with_flags(&target, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| tf("import.error_open", &[("error", &e)]))?;
    Ok((dir, connection))
}

fn parse_time(value: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|d| d.with_timezone(&Local))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
                .ok()
                .and_then(|n| n.and_local_timezone(Local).single())
        })
}

fn has_table(connection: &Connection, name: &str) -> bool {
    connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .is_ok()
}

fn stamp_seconds(stamp: &str) -> Option<u64> {
    let parts: Vec<f64> = stamp.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [m, s] => m * 60.0 + s,
        [h, m, s] => h * 3600.0 + m * 60.0 + s,
        _ => return None,
    };
    Some(seconds as u64)
}

pub fn merge_transcripts(tracks: &[(String, String)]) -> Option<String> {
    let speakers: Vec<Option<&str>> = tracks
        .iter()
        .map(|(engine, _)| {
            if engine.ends_with(":mic") {
                Some("Você")
            } else if engine.ends_with(":sys") {
                Some("Outros")
            } else {
                None
            }
        })
        .collect();
    let multiple = tracks.len() > 1;
    let mut stamped: Vec<(u64, usize, String)> = Vec::new();
    let mut loose: Vec<String> = Vec::new();
    for (index, ((_, content), speaker)) in tracks.iter().zip(&speakers).enumerate() {
        for line in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let parsed = line
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .and_then(|(stamp, text)| Some((stamp_seconds(stamp)?, stamp, text.trim())));
            let prefix = match speaker {
                Some(who) if multiple => format!("{who}: "),
                _ => String::new(),
            };
            match parsed {
                Some((seconds, stamp, text)) => stamped.push((seconds, index, format!("[{stamp}] {prefix}{text}"))),
                None => loose.push(format!("{prefix}{line}")),
            }
        }
    }
    stamped.sort_by_key(|(seconds, index, _)| (*seconds, *index));
    let mut lines: Vec<String> = stamped.into_iter().map(|(_, _, line)| line).collect();
    if !loose.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(loose);
    }
    let text = lines.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn read(db: &Path) -> Result<KbData, String> {
    let (dir, connection) = snapshot(db)?;
    let result = read_connection(&connection);
    drop(connection);
    let _ = std::fs::remove_dir_all(dir);
    result
}

fn read_connection(connection: &Connection) -> Result<KbData, String> {
    let error = |e: rusqlite::Error| e.to_string();
    let mut projects: HashMap<i64, String> = HashMap::new();
    if has_table(connection, "projects") {
        let mut stmt = connection.prepare("SELECT id, name FROM projects").map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(error)?;
        projects.extend(rows.flatten());
    }
    let mut columns: Vec<(i64, String)> = Vec::new();
    if has_table(connection, "columns") {
        let deleted = connection.prepare("SELECT deleted_at FROM columns LIMIT 0").is_ok();
        let sql = if deleted {
            "SELECT id, name FROM columns WHERE deleted_at IS NULL ORDER BY position"
        } else {
            "SELECT id, name FROM columns ORDER BY position"
        };
        let mut stmt = connection.prepare(sql).map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(error)?;
        columns.extend(rows.flatten());
    }
    let column_names: HashMap<i64, String> = columns.iter().cloned().collect();
    let mut cards: Vec<KbCard> = Vec::new();
    if has_table(connection, "cards") {
        let mut stmt = connection
            .prepare(
                "SELECT id, title, description, column_id, project_id, archived_at \
                 FROM cards ORDER BY column_id, position",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(KbCard {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    description: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    column: column_names.get(&r.get::<_, i64>(3)?).cloned().unwrap_or_default(),
                    project: r.get::<_, Option<i64>>(4)?.and_then(|id| projects.get(&id).cloned()),
                    archived: r.get::<_, Option<String>>(5)?.is_some(),
                    ..Default::default()
                })
            })
            .map_err(error)?;
        cards.extend(rows.flatten());
    }
    if has_table(connection, "card_tags") {
        let mut stmt = connection
            .prepare("SELECT card_id, tag FROM card_tags")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(error)?;
        for (card_id, tag) in rows.flatten() {
            if let Some(card) = cards.iter_mut().find(|c| c.id == card_id) {
                card.tags.push(tag);
            }
        }
    }
    if has_table(connection, "activity_periods") {
        let mut stmt = connection
            .prepare("SELECT card_id, started_at, ended_at FROM activity_periods ORDER BY started_at")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(error)?;
        for (card_id, started, ended) in rows.flatten() {
            if let Some(card) = cards.iter_mut().find(|c| c.id == card_id) {
                card.periods.push((started, ended));
            }
        }
    }
    let card_info: HashMap<i64, (String, Option<String>)> = cards
        .iter()
        .map(|c| (c.id, (c.title.clone(), c.project.clone())))
        .collect();
    let mut recordings: Vec<KbRecording> = Vec::new();
    if has_table(connection, "recording_sessions") {
        let mut stmt = connection
            .prepare(
                "SELECT id, card_id, origin, started_at, mic_path, sys_path, duration_s \
                 FROM recording_sessions WHERE discarded = 0 ORDER BY started_at",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                let card_id: Option<i64> = r.get(1)?;
                let (card, project) = card_id
                    .and_then(|id| card_info.get(&id).cloned())
                    .map(|(title, project)| (Some(title), project))
                    .unwrap_or((None, None));
                let audio: Vec<PathBuf> = [r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?]
                    .into_iter()
                    .flatten()
                    .filter(|p| !p.trim().is_empty())
                    .map(PathBuf::from)
                    .collect();
                Ok(KbRecording {
                    id: r.get(0)?,
                    origin: r.get(2)?,
                    started: parse_time(&r.get::<_, String>(3)?),
                    duration_ms: r.get::<_, i64>(6)?.max(0) as u64 * 1000,
                    audio,
                    card,
                    project,
                    ..Default::default()
                })
            })
            .map_err(error)?;
        recordings.extend(rows.flatten());
    }
    let index: HashMap<i64, usize> = recordings.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
    if has_table(connection, "session_markers") {
        let mut stmt = connection
            .prepare("SELECT session_id, at_ms, note FROM session_markers ORDER BY at_ms")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(error)?;
        for (session, at_ms, label) in rows.flatten() {
            if let Some(&i) = index.get(&session) {
                recordings[i].markers.push(Marker {
                    at_ms: at_ms.max(0) as u64,
                    label,
                });
            }
        }
    }
    if has_table(connection, "session_frames") {
        let mut stmt = connection
            .prepare("SELECT session_id, at_ms, screen, path, width, height FROM session_frames ORDER BY at_ms")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(error)?;
        for (session, at_ms, screen, path, width, height) in rows.flatten() {
            if let Some(&i) = index.get(&session) {
                recordings[i].frames.push((
                    at_ms.max(0) as u64,
                    screen.max(0) as u32,
                    PathBuf::from(path),
                    width.max(0) as u32,
                    height.max(0) as u32,
                ));
            }
        }
    }
    if has_table(connection, "transcripts") {
        let mut stmt = connection
            .prepare("SELECT session_id, engine, content FROM transcripts ORDER BY session_id, id")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(error)?;
        let mut grouped: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        for (session, engine, content) in rows.flatten() {
            grouped.entry(session).or_default().push((engine, content));
        }
        for (session, tracks) in grouped {
            if let Some(&i) = index.get(&session) {
                recordings[i].transcript = merge_transcripts(&tracks);
            }
        }
    }
    Ok(KbData {
        recordings,
        cards,
        columns: columns.into_iter().map(|(_, name)| name).collect(),
    })
}

pub fn already_imported() -> std::collections::HashSet<String> {
    sooth_recordings::list()
        .into_iter()
        .filter_map(|s| s.source)
        .map(|source| import_key(&source).to_string())
        .collect()
}

pub struct Imported {
    pub session: Session,
    pub stem: String,
    pub content: String,
}

fn safe_name(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if "/\\:*?\"<>|#^[]".contains(c) { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(80).collect()
}

fn copy_into(session_dir: &Path, sub: &str, source: &Path) -> Option<String> {
    let name = source.file_name()?.to_string_lossy().to_string();
    let relative = if sub.is_empty() { name } else { format!("{sub}/{name}") };
    let target = session_dir.join(&relative);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    std::fs::copy(source, &target).ok()?;
    Some(relative)
}

pub fn import_recording(recording: &KbRecording, vault_root: &Path, copy_media: bool) -> Result<Imported, String> {
    let started = recording.started.unwrap_or_else(Local::now);
    let id = sooth_recordings::new_id(started);
    let origin = if recording.origin == "auto" { "auto" } else { "manual" };
    let mut session = Session::new(&id, origin, started);
    session.title = recording.card.clone().unwrap_or_default();
    session.duration_ms = recording.duration_ms;
    session.vault = Some(vault_root.to_string_lossy().to_string());
    session.card = recording.card.clone();
    session.project = recording.project.clone();
    session.source = Some(recording.source());
    session.markers = recording.markers.clone();
    let dir = session.dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for audio in &recording.audio {
        let stored = if copy_media && audio.exists() {
            copy_into(&dir, "", audio).unwrap_or_else(|| audio.to_string_lossy().to_string())
        } else {
            audio.to_string_lossy().to_string()
        };
        session.audio.push(stored);
    }
    for (at_ms, screen, path, width, height) in &recording.frames {
        let file = if copy_media && path.exists() {
            copy_into(&dir, "frames", path).unwrap_or_else(|| path.to_string_lossy().to_string())
        } else {
            path.to_string_lossy().to_string()
        };
        session.frames.push(Frame {
            at_ms: *at_ms,
            file,
            screen: *screen,
            width: *width,
            height: *height,
        });
    }
    if session.duration_ms == 0
        && let Some(audio) = session.main_audio()
        && let Ok(reader) = oggopus::OpusFileReader::open(&audio)
    {
        session.duration_ms = (reader.duration_seconds() * 1000.0) as u64;
    }
    if let Some(text) = &recording.transcript {
        std::fs::write(dir.join(sooth_recordings::TRANSCRIPT_FILE), text).map_err(|e| e.to_string())?;
        session.transcript = Some(sooth_recordings::TRANSCRIPT_FILE.to_string());
        session.transcribed_at = Some(Local::now().to_rfc3339());
    }
    sooth_recordings::save(&session).map_err(|e| e.to_string())?;
    let kind = if origin == "auto" { "Reunião" } else { "Gravação" };
    let mut stem = format!("{} {kind}", started.format("%Y-%m-%d %H.%M"));
    if let Some(card) = &recording.card {
        let card = safe_name(card);
        if !card.is_empty() {
            stem = format!("{stem} - {card}");
        }
    }
    let mut content = format!(
        "---\ntags: [{}]\ndata: {}\nduracao: {}\ngravacao: {}\norigem: legacy\n",
        if origin == "auto" { "reuniao" } else { "gravacao" },
        started.format("%Y-%m-%d %H:%M"),
        session.duration_text(),
        session.id,
    );
    if let Some(card) = &recording.card {
        content.push_str(&format!("card: \"{}\"\n", card.replace('"', "'")));
    }
    if let Some(project) = &recording.project {
        content.push_str(&format!("projeto: \"{}\"\n", project.replace('"', "'")));
    }
    content.push_str(&format!(
        "---\n# {kind} {}\n\n{}\n",
        started.format("%d/%m/%Y %H:%M"),
        session.link()
    ));
    let markers = sooth_recordings::markers_block(&session.markers);
    if !markers.is_empty() {
        content.push_str(&markers);
        content.push('\n');
    }
    if let Some(text) = &recording.transcript {
        content.push_str(&sooth_recordings::transcript_callout(&session, text));
        content.push('\n');
    }
    content.push_str("\n## Notas\n\n");
    Ok(Imported { session, stem, content })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(dir: &Path) -> PathBuf {
        let db = dir.join("legacy.db");
        let connection = Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE columns (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, created_at TEXT, deleted_at TEXT);
                 CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT, group_name TEXT, archived INTEGER, created_at TEXT);
                 CREATE TABLE cards (id INTEGER PRIMARY KEY, column_id INTEGER, position INTEGER, title TEXT, description TEXT, project_id INTEGER, estimate_minutes INTEGER, created_at TEXT, updated_at TEXT, archived_at TEXT);
                 CREATE TABLE card_tags (card_id INTEGER, tag TEXT);
                 CREATE TABLE activity_periods (id INTEGER PRIMARY KEY, card_id INTEGER, started_at TEXT, ended_at TEXT);
                 CREATE TABLE recording_sessions (id INTEGER PRIMARY KEY, card_id INTEGER, origin TEXT, started_at TEXT, ended_at TEXT, mic_path TEXT, sys_path TEXT, format TEXT, sample_rate INTEGER, duration_s INTEGER, discarded INTEGER);
                 CREATE TABLE session_markers (id INTEGER PRIMARY KEY, session_id INTEGER, at_ms INTEGER, note TEXT);
                 CREATE TABLE transcripts (id INTEGER PRIMARY KEY, session_id INTEGER, engine TEXT, language TEXT, content TEXT, created_at TEXT);
                 CREATE TABLE session_frames (id INTEGER PRIMARY KEY, session_id INTEGER, screen INTEGER, at_ms INTEGER, path TEXT, width INTEGER, height INTEGER, bytes INTEGER, hash TEXT, created_at TEXT);
                 INSERT INTO columns VALUES (1, 'Fazendo', 0, '', NULL), (2, 'Feito', 1, '', NULL);
                 INSERT INTO projects VALUES (7, 'Projeto Alfa', '', 0, '');
                 INSERT INTO cards VALUES (3, 1, 0, 'Pipeline de dados', 'desc', 7, NULL, '2026-11-20T10:00:00Z', '', NULL);
                 INSERT INTO card_tags VALUES (3, 'dados');
                 INSERT INTO activity_periods VALUES (1, 3, '2026-11-26T12:00:00Z', '2026-11-26T13:30:00Z');
                 INSERT INTO recording_sessions VALUES (10, 3, 'auto', '2026-11-26T08:22:05.9Z', NULL, '/nope/session.ogg', NULL, 'oggopus', 48000, 165, 0);
                 INSERT INTO recording_sessions VALUES (11, NULL, 'manual', '2026-11-26T09:00:00Z', NULL, '/nope/b.ogg', NULL, 'oggopus', 48000, 5, 1);
                 INSERT INTO session_markers VALUES (1, 10, 65000, 'decisão');
                 INSERT INTO transcripts VALUES (1, 10, 'remote:mic', 'pt', '[00:03] eu falei', '');
                 INSERT INTO transcripts VALUES (2, 10, 'remote:sys', 'pt', '[00:01] eles falaram', '');
                 INSERT INTO session_frames VALUES (1, 10, 0, 2000, '/nope/f.webp', 1920, 1080, 10, 'h', '');",
            )
            .unwrap();
        db
    }

    #[test]
    fn reads_a_snapshot_and_merges_tracks() {
        let dir = std::env::temp_dir().join(format!("sooth-kb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = fixture(&dir);
        let before = std::fs::read(&db).unwrap();
        let data = read(&db).unwrap();
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert_eq!(data.recordings.len(), 1);
        let recording = &data.recordings[0];
        assert_eq!(recording.card.as_deref(), Some("Pipeline de dados"));
        assert_eq!(recording.project.as_deref(), Some("Projeto Alfa"));
        assert_eq!(recording.duration_ms, 165_000);
        assert_eq!(recording.markers[0].label, "decisão");
        assert_eq!(recording.frames.len(), 1);
        assert_eq!(
            recording.transcript.as_deref(),
            Some("[00:01] Outros: eles falaram\n[00:03] Você: eu falei")
        );
        assert_eq!(data.columns, vec!["Fazendo", "Feito"]);
        assert_eq!(data.cards[0].tags, vec!["dados"]);
        assert_eq!(data.cards[0].periods.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_databases_by_their_tables() {
        let data = std::env::temp_dir().join(format!("sooth-kb-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let app = data.join("some-app");
        std::fs::create_dir_all(&app).unwrap();
        fixture(&app);
        let other = data.join("other");
        std::fs::create_dir_all(&other).unwrap();
        Connection::open(other.join("x.db"))
            .unwrap()
            .execute_batch("CREATE TABLE cards (id INTEGER);")
            .unwrap();
        assert_eq!(databases_in(&data), vec![app.join("legacy.db")]);
        assert_eq!(import_key("legacy:12"), "12");
        assert_eq!(import_key("old:7:2026-11-26T12:00:00Z"), "7:2026-11-26T12:00:00Z");
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn single_track_has_no_speaker() {
        let merged = merge_transcripts(&[("remote:mix".into(), "[00:01] oi\nsem tempo".into())]);
        assert_eq!(merged.as_deref(), Some("[00:01] oi\n\nsem tempo"));
    }
}
