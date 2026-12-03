pub mod config;
mod i18n;
pub mod moment;
pub mod parse;
pub mod proposals;
pub mod search;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use regex::Regex;

use crate::config::{AppConfig, DailyNotesConfig, TemplatesConfig};
use crate::parse::{LineKind, LineScanner, Link, LinkKind, NoteMeta};

static TASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s+\[(.)\]\s?(.*)$").expect("task regex"));
static DUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:📅\s*|@\{)(\d{4}-\d{2}-\d{2})\}?").expect("due regex"));

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub path: String,
    pub line: usize,
    pub text: String,
    pub done: bool,
    pub due: Option<chrono::NaiveDate>,
}

pub const TRASH_DIR: &str = ".trash";

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{}", crate::i18n::tf("vault.file_exists", &[("path", &.0)]))]
    Exists(String),
    #[error("{}", crate::i18n::tf("vault.invalid_path", &[("path", &.0)]))]
    InvalidPath(String),
}

pub type Result<T> = std::result::Result<T, VaultError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Note,
    Image,
    Audio,
    Video,
    Pdf,
    Canvas,
    Other,
}

impl FileKind {
    pub fn of(path: &str) -> Self {
        let lower = path.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        match ext {
            "md" => FileKind::Note,
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "webp" | "avif" => FileKind::Image,
            "mp3" | "webm" | "wav" | "m4a" | "ogg" | "3gp" | "flac" | "opus" | "oga" => FileKind::Audio,
            "mp4" | "ogv" | "mov" | "mkv" => FileKind::Video,
            "pdf" => FileKind::Pdf,
            "canvas" => FileKind::Canvas,
            _ => FileKind::Other,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub kind: FileKind,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub size: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Note {
    pub meta: NoteMeta,
    pub content: String,
}

#[derive(Clone, Debug)]
pub struct Backlink {
    pub source: String,
    pub link: Link,
}

pub struct ScanResult {
    pub files: BTreeMap<String, FileEntry>,
    pub folders: BTreeSet<String>,
    pub notes: HashMap<String, Note>,
}

pub struct Vault {
    pub root: PathBuf,
    pub app: AppConfig,
    pub daily: DailyNotesConfig,
    pub templates: TemplatesConfig,
    pub files: BTreeMap<String, FileEntry>,
    pub folders: BTreeSet<String>,
    pub notes: HashMap<String, Note>,
    by_name: HashMap<String, Vec<String>>,
    backlinks: HashMap<String, Vec<Backlink>>,
    pub unresolved: BTreeMap<String, Vec<String>>,
    outgoing: HashMap<String, Outgoing>,
    memo: Mutex<Memo>,
    pub generation: u64,
}

type Mentions = Vec<(String, usize, String)>;

#[derive(Default)]
struct Memo {
    generation: u64,
    open_tasks: Option<Arc<Vec<Task>>>,
    all_tasks: Option<Arc<Vec<Task>>>,
    mentions: Option<(String, usize, Arc<Mentions>)>,
}

#[derive(Default)]
struct Outgoing {
    targets: Vec<String>,
    missing: Vec<String>,
}

pub fn to_rel(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    Some(parts.join("/"))
}

pub fn is_hidden(rel: &str) -> bool {
    rel.split('/').any(|part| part.starts_with('.'))
}

pub fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

pub fn name_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(_, n)| n).unwrap_or(rel)
}

pub fn stem_of(rel: &str) -> &str {
    let name = name_of(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

pub fn join(folder: &str, name: &str) -> String {
    let folder = folder.trim_matches('/');
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

pub fn normalize(rel: &str) -> String {
    let unified = rel.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in unified.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

enum Change {
    None,
    Content(String),
    Touched,
    Structure,
}

pub fn dated_folder(base: &str, date: chrono::NaiveDate) -> String {
    join(&normalize(base), &date.format("%Y/%m/%d").to_string())
}

fn sort_backlinks(list: &mut [Backlink]) {
    list.sort_by(|a, b| a.source.cmp(&b.source).then(a.link.line.cmp(&b.link.line)));
}

fn name_key(rel: &str) -> String {
    stem_of(rel).to_lowercase()
}

fn read_note(path: &Path) -> Option<Note> {
    let bytes = std::fs::read(path).ok()?;
    let content = String::from_utf8_lossy(&bytes).to_string();
    Some(Note {
        meta: parse::parse_note(&content),
        content,
    })
}

fn entry_for(path: &Path) -> Option<FileEntry> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(FileEntry {
        kind: FileKind::of(&path.to_string_lossy()),
        modified: metadata.modified().ok(),
        created: metadata.created().ok(),
        size: metadata.len(),
    })
}

fn scan_with(root: &Path, dir: &Path, mut reuse: impl FnMut(&str, &FileEntry) -> Option<Note>) -> ScanResult {
    let mut result = ScanResult {
        files: BTreeMap::new(),
        folders: BTreeSet::new(),
        notes: HashMap::new(),
    };
    let walker = walkdir::WalkDir::new(dir)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.'));
    for entry in walker.flatten() {
        let Some(rel) = to_rel(root, entry.path()) else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        if entry.file_type().is_dir() {
            result.folders.insert(rel);
            continue;
        }
        let Some(file) = entry_for(entry.path()) else {
            continue;
        };
        if file.kind == FileKind::Note
            && let Some(note) = reuse(&rel, &file).or_else(|| read_note(entry.path()))
        {
            result.notes.insert(rel.clone(), note);
        }
        result.files.insert(rel, file);
    }
    result
}

pub fn scan(root: &Path) -> ScanResult {
    scan_with(root, root, |_, _| None)
}

impl Vault {
    pub fn empty(root: PathBuf) -> Self {
        Self {
            app: config::load_app(&root),
            daily: config::load_daily(&root),
            templates: config::load_templates(&root),
            root,
            files: BTreeMap::new(),
            folders: BTreeSet::new(),
            notes: HashMap::new(),
            by_name: HashMap::new(),
            backlinks: HashMap::new(),
            unresolved: BTreeMap::new(),
            outgoing: HashMap::new(),
            memo: Mutex::default(),
            generation: 0,
        }
    }

    pub fn open(root: PathBuf) -> Self {
        let result = scan(&root);
        let mut vault = Self::empty(root);
        vault.apply_scan(result);
        vault
    }

    pub fn apply_scan(&mut self, result: ScanResult) {
        self.files = result.files;
        self.folders = result.folders;
        self.notes = result.notes;
        self.rebuild();
    }

    pub fn rescan(&mut self) -> bool {
        self.reload_config();
        let mut previous = std::mem::take(&mut self.notes);
        let old_files = &self.files;
        let mut reread = Vec::new();
        let result = scan_with(&self.root, &self.root, |rel, entry| {
            let same = old_files
                .get(rel)
                .is_some_and(|old| old.modified == entry.modified && old.size == entry.size);
            let kept = if same { previous.remove(rel) } else { None };
            if kept.is_none() {
                reread.push(rel.to_string());
            }
            kept
        });
        let moved = result.folders != self.folders
            || result.files.len() != self.files.len()
            || result.files.keys().ne(self.files.keys());
        self.files = result.files;
        self.folders = result.folders;
        self.notes = result.notes;
        if moved || self.relink_is_slower(reread.len()) {
            self.rebuild();
        } else {
            for rel in &reread {
                self.relink(rel);
            }
        }
        moved || !reread.is_empty()
    }

    pub fn reload_config(&mut self) {
        self.app = config::load_app(&self.root);
        self.daily = config::load_daily(&self.root);
        self.templates = config::load_templates(&self.root);
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.root.to_string_lossy().to_string())
    }

    pub fn abs(&self, rel: &str) -> PathBuf {
        let mut path = self.root.clone();
        for part in rel.split('/').filter(|p| !p.is_empty()) {
            path.push(part);
        }
        path
    }

    pub fn rel(&self, path: &Path) -> Option<String> {
        to_rel(&self.root, path)
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.files.contains_key(rel) || self.folders.contains(rel)
    }

    pub fn is_folder(&self, rel: &str) -> bool {
        self.folders.contains(rel)
    }

    pub fn rebuild(&mut self) {
        self.by_name.clear();
        for rel in self.files.keys() {
            self.by_name.entry(name_key(rel)).or_default().push(rel.clone());
            let full = name_of(rel).to_lowercase();
            if full.ends_with(".md") {
                self.by_name.entry(full).or_default().push(rel.clone());
            }
        }
        for paths in self.by_name.values_mut() {
            paths.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
            paths.dedup();
        }
        self.rebuild_links();
    }

    fn rebuild_links(&mut self) {
        let mut backlinks: HashMap<String, Vec<Backlink>> = HashMap::new();
        let mut unresolved: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut outgoing: HashMap<String, Outgoing> = HashMap::new();
        for (source, note) in &self.notes {
            let out = outgoing.entry(source.clone()).or_default();
            for link in &note.meta.links {
                if link.target.is_empty() {
                    continue;
                }
                match self.resolve(&link.target, source) {
                    Some(target) => {
                        if !out.targets.contains(&target) {
                            out.targets.push(target.clone());
                        }
                        backlinks.entry(target).or_default().push(Backlink {
                            source: source.clone(),
                            link: link.clone(),
                        });
                    }
                    None => {
                        if !out.missing.contains(&link.target) {
                            out.missing.push(link.target.clone());
                        }
                        let sources = unresolved.entry(link.target.clone()).or_default();
                        if !sources.contains(source) {
                            sources.push(source.clone());
                        }
                    }
                }
            }
        }
        for list in backlinks.values_mut() {
            sort_backlinks(list);
        }
        self.backlinks = backlinks;
        self.unresolved = unresolved;
        self.outgoing = outgoing;
        self.generation += 1;
    }

    fn relink_is_slower(&self, changed: usize) -> bool {
        changed * 4 > self.notes.len().max(64)
    }

    fn relink(&mut self, source: &str) {
        if let Some(old) = self.outgoing.remove(source) {
            for target in old.targets {
                if let Some(list) = self.backlinks.get_mut(&target) {
                    list.retain(|b| b.source != source);
                    if list.is_empty() {
                        self.backlinks.remove(&target);
                    }
                }
            }
            for missing in old.missing {
                if let Some(list) = self.unresolved.get_mut(&missing) {
                    list.retain(|s| s != source);
                    if list.is_empty() {
                        self.unresolved.remove(&missing);
                    }
                }
            }
        }
        let resolved: Vec<(Link, Option<String>)> = self
            .notes
            .get(source)
            .map(|note| {
                note.meta
                    .links
                    .iter()
                    .filter(|link| !link.target.is_empty())
                    .map(|link| (link.clone(), self.resolve(&link.target, source)))
                    .collect()
            })
            .unwrap_or_default();
        if self.notes.contains_key(source) {
            let mut out = Outgoing::default();
            for (link, target) in resolved {
                match target {
                    Some(target) => {
                        if !out.targets.contains(&target) {
                            out.targets.push(target.clone());
                        }
                        self.backlinks.entry(target).or_default().push(Backlink {
                            source: source.to_string(),
                            link,
                        });
                    }
                    None => {
                        if !out.missing.contains(&link.target) {
                            out.missing.push(link.target.clone());
                        }
                        let sources = self.unresolved.entry(link.target).or_default();
                        if !sources.iter().any(|s| s == source) {
                            sources.push(source.to_string());
                        }
                    }
                }
            }
            for target in &out.targets {
                if let Some(list) = self.backlinks.get_mut(target) {
                    sort_backlinks(list);
                }
            }
            self.outgoing.insert(source.to_string(), out);
        }
        self.generation += 1;
    }

    pub fn resolve(&self, target: &str, from: &str) -> Option<String> {
        let target = target.trim();
        if target.is_empty() {
            return Some(from.to_string());
        }
        let cleaned = normalize(target.trim_start_matches('/'));
        if cleaned.is_empty() {
            return None;
        }
        for candidate in [cleaned.clone(), format!("{cleaned}.md")] {
            if self.files.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        let relative = normalize(&join(parent_of(from), target));
        for candidate in [relative.clone(), format!("{relative}.md")] {
            if self.files.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        let has_folder = cleaned.contains('/');
        let name = name_of(&cleaned).to_lowercase();
        let keys = [name.clone(), name_key(&name)];
        let folder_suffix = has_folder.then(|| parent_of(&cleaned).to_lowercase());
        for key in keys {
            let Some(candidates) = self.by_name.get(&key) else {
                continue;
            };
            let matching: Vec<&String> = candidates
                .iter()
                .filter(|c| {
                    let lower = c.to_lowercase();
                    let name_ok = name_of(&lower) == name || name_key(&lower) == name;
                    let folder_ok = folder_suffix
                        .as_ref()
                        .is_none_or(|suffix| parent_of(&lower).ends_with(suffix.as_str()));
                    name_ok && folder_ok
                })
                .collect();
            if matching.is_empty() {
                continue;
            }
            let from_folder = parent_of(from);
            if let Some(same) = matching.iter().find(|c| parent_of(c) == from_folder) {
                return Some((*same).clone());
            }
            return Some(matching[0].clone());
        }
        None
    }

    pub fn backlinks_of(&self, rel: &str) -> &[Backlink] {
        self.backlinks.get(rel).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn outgoing(&self, rel: &str) -> Vec<(Link, Option<String>)> {
        let Some(note) = self.notes.get(rel) else {
            return Vec::new();
        };
        note.meta
            .links
            .iter()
            .map(|link| (link.clone(), self.resolve(&link.target, rel)))
            .collect()
    }

    fn memo(&self) -> std::sync::MutexGuard<'_, Memo> {
        let mut memo = self.memo.lock().unwrap_or_else(|e| e.into_inner());
        if memo.generation != self.generation {
            *memo = Memo {
                generation: self.generation,
                ..Default::default()
            };
        }
        memo
    }

    pub fn unlinked_mentions(&self, rel: &str, limit: usize) -> Arc<Mentions> {
        if let Some((cached_rel, cached_limit, mentions)) = &self.memo().mentions
            && cached_rel == rel
            && *cached_limit == limit
        {
            return mentions.clone();
        }
        let mentions = Arc::new(self.find_unlinked_mentions(rel, limit));
        self.memo().mentions = Some((rel.to_string(), limit, mentions.clone()));
        mentions
    }

    fn find_unlinked_mentions(&self, rel: &str, limit: usize) -> Mentions {
        let mut names = vec![stem_of(rel).to_string()];
        if let Some(note) = self.notes.get(rel) {
            names.extend(note.meta.aliases.iter().cloned());
        }
        let names: Vec<String> = names
            .into_iter()
            .filter(|n| n.chars().count() >= 3)
            .map(|n| n.to_lowercase())
            .collect();
        if names.is_empty() {
            return Vec::new();
        }
        let linked: BTreeSet<&str> = self.backlinks_of(rel).iter().map(|b| b.source.as_str()).collect();
        let mut out = Vec::new();
        let mut sources: Vec<&String> = self.notes.keys().collect();
        sources.sort();
        for source in sources {
            if source == rel || linked.contains(source.as_str()) {
                continue;
            }
            let note = &self.notes[source];
            for (line_no, line, kind) in parse::LineScanner::new(&note.content, note.meta.frontmatter_lines) {
                if !matches!(kind, parse::LineKind::Text) {
                    continue;
                }
                let lower = line.to_lowercase();
                if names.iter().any(|name| contains_word(&lower, name)) {
                    out.push((source.clone(), line_no, line.trim().to_string()));
                    if out.len() >= limit {
                        return out;
                    }
                    break;
                }
            }
        }
        out
    }

    pub fn tags(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for note in self.notes.values() {
            for name in note.meta.tag_names() {
                *counts.entry(name).or_insert(0) += 1;
            }
        }
        counts
    }

    pub fn notes_with_tag(&self, tag: &str) -> Vec<String> {
        let wanted = tag.trim_start_matches('#').to_lowercase();
        let mut out: Vec<String> = self
            .notes
            .iter()
            .filter(|(_, note)| {
                note.meta.tags.iter().any(|t| {
                    let lower = t.name.to_lowercase();
                    lower == wanted || lower.starts_with(&format!("{wanted}/"))
                })
            })
            .map(|(rel, _)| rel.clone())
            .collect();
        out.sort();
        out
    }

    pub fn is_unique_name(&self, rel: &str) -> bool {
        let key = if rel.ends_with(".md") {
            name_key(rel)
        } else {
            name_of(rel).to_lowercase()
        };
        self.by_name.get(&key).is_none_or(|paths| paths.len() <= 1)
    }

    pub fn link_text(&self, target: &str, from: &str) -> String {
        let without_md = target.strip_suffix(".md").unwrap_or(target);
        match self.app.new_link_format.as_str() {
            "absolute" => without_md.to_string(),
            "relative" => relative_path(parent_of(from), without_md),
            _ => {
                if self.is_unique_name(target) {
                    if target.ends_with(".md") {
                        stem_of(target).to_string()
                    } else {
                        name_of(target).to_string()
                    }
                } else {
                    without_md.to_string()
                }
            }
        }
    }

    pub fn make_link(&self, target: &str, from: &str, subpath: &str, alias: &str, embed: bool) -> String {
        let bang = if embed { "!" } else { "" };
        if self.app.use_markdown_links {
            let path = match self.app.new_link_format.as_str() {
                "absolute" => target.to_string(),
                "relative" => relative_path(parent_of(from), target),
                _ => {
                    if self.is_unique_name(target) {
                        name_of(target).to_string()
                    } else {
                        target.to_string()
                    }
                }
            };
            let label = if alias.is_empty() {
                stem_of(target).to_string()
            } else {
                alias.to_string()
            };
            return format!(
                "{bang}[{label}]({}{})",
                parse::percent_encode_path(&path),
                parse::percent_encode_path(subpath)
            );
        }
        let mut inner = self.link_text(target, from);
        inner.push_str(subpath);
        if !alias.is_empty() {
            inner.push('|');
            inner.push_str(alias);
        }
        format!("{bang}[[{inner}]]")
    }

    pub fn unique_path(&self, folder: &str, stem: &str, extension: &str) -> String {
        let ext = if extension.is_empty() || extension.starts_with('.') {
            extension.to_string()
        } else {
            format!(".{extension}")
        };
        let mut candidate = join(folder, &format!("{stem}{ext}"));
        let mut counter = 1;
        while self.exists(&candidate) || self.abs(&candidate).exists() {
            candidate = join(folder, &format!("{stem} {counter}{ext}"));
            counter += 1;
        }
        candidate
    }

    pub fn attachment_folder(&self, from: &str) -> String {
        let setting = self.app.attachment_folder.trim();
        if setting.is_empty() || setting == "/" {
            return String::new();
        }
        if setting == "./" || setting == "." {
            return parent_of(from).to_string();
        }
        if let Some(sub) = setting.strip_prefix("./") {
            return normalize(&join(parent_of(from), sub));
        }
        normalize(setting)
    }

    pub fn attachment_path(&self, file_name: &str, from: &str) -> String {
        let folder = self.attachment_folder(from);
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((s, e)) => (s, format!(".{e}")),
            None => (file_name, String::new()),
        };
        self.unique_path(&folder, stem, &ext)
    }

    pub fn new_note_folder(&self, from: Option<&str>) -> String {
        match self.app.new_file_location.as_str() {
            "current" => from.map(|f| parent_of(f).to_string()).unwrap_or_default(),
            "folder" => normalize(&self.app.new_file_folder),
            _ => String::new(),
        }
    }

    pub fn ensure_folder(&mut self, rel: &str) -> Result<()> {
        let rel = normalize(rel);
        if rel.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(self.abs(&rel))?;
        let mut current = String::new();
        for part in rel.split('/') {
            current = join(&current, part);
            self.folders.insert(current.clone());
        }
        Ok(())
    }

    pub fn write(&mut self, rel: &str, data: &[u8]) -> Result<()> {
        let rel = normalize(rel);
        if rel.is_empty() || is_hidden(&rel) && !rel.starts_with(".obsidian/") && !rel.starts_with(".sooth/") {
            return Err(VaultError::InvalidPath(rel));
        }
        self.ensure_folder(parent_of(&rel))?;
        let path = self.abs(&rel);
        let temp = path.with_file_name(format!(".{}.sooth-tmp", name_of(&rel)));
        std::fs::write(&temp, data)?;
        if std::fs::rename(&temp, &path).is_err() {
            let _ = std::fs::remove_file(&temp);
            std::fs::write(&path, data)?;
        }
        self.refresh(&rel);
        Ok(())
    }

    pub fn write_text(&mut self, rel: &str, text: &str) -> Result<()> {
        self.write(rel, text.as_bytes())
    }

    pub fn read_text(&self, rel: &str) -> Result<String> {
        if let Some(note) = self.notes.get(rel) {
            return Ok(note.content.clone());
        }
        let bytes = std::fs::read(self.abs(rel))?;
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    pub fn refresh(&mut self, rel: &str) -> bool {
        self.refresh_many(&[rel.to_string()])[0]
    }

    pub fn refresh_many(&mut self, rels: &[String]) -> Vec<bool> {
        let changes: Vec<Change> = rels.iter().map(|rel| self.refresh_entry(rel)).collect();
        if changes.iter().any(|c| matches!(c, Change::Structure)) {
            self.rebuild();
        } else {
            let notes: Vec<&String> = changes
                .iter()
                .filter_map(|c| match c {
                    Change::Content(rel) => Some(rel),
                    _ => None,
                })
                .collect();
            if self.relink_is_slower(notes.len()) {
                self.rebuild_links();
            } else if notes.is_empty() {
                if changes.iter().any(|c| matches!(c, Change::Touched)) {
                    self.generation += 1;
                }
            } else {
                for rel in notes {
                    self.relink(rel);
                }
            }
        }
        changes.iter().map(|c| !matches!(c, Change::None)).collect()
    }

    fn refresh_entry(&mut self, rel: &str) -> Change {
        if is_hidden(rel) {
            return Change::None;
        }
        let path = self.abs(rel);
        if path.is_dir() {
            let mut changed = self.folders.insert(rel.to_string());
            let mut result = scan_subtree(&self.root, &path);
            for folder in result.folders {
                changed |= self.folders.insert(folder);
            }
            for (file, entry) in result.files {
                let same = self
                    .files
                    .get(&file)
                    .is_some_and(|old| old.modified == entry.modified && old.size == entry.size)
                    && (entry.kind != FileKind::Note || self.notes.contains_key(&file));
                if same {
                    continue;
                }
                if let Some(note) = result.notes.remove(&file) {
                    self.notes.insert(file.clone(), note);
                }
                self.files.insert(file, entry);
                changed = true;
            }
            return if changed { Change::Structure } else { Change::None };
        }
        match entry_for(&path) {
            Some(entry) => {
                let unchanged = self
                    .files
                    .get(rel)
                    .is_some_and(|old| old.modified == entry.modified && old.size == entry.size)
                    && (entry.kind != FileKind::Note || self.notes.contains_key(rel));
                if unchanged {
                    return Change::None;
                }
                let is_new = !self.files.contains_key(rel);
                let is_note = entry.kind == FileKind::Note;
                if is_note {
                    match read_note(&path) {
                        Some(note) => {
                            self.notes.insert(rel.to_string(), note);
                        }
                        None => {
                            self.notes.remove(rel);
                        }
                    }
                }
                self.files.insert(rel.to_string(), entry);
                let mut folder = parent_of(rel).to_string();
                while !folder.is_empty() {
                    self.folders.insert(folder.clone());
                    folder = parent_of(&folder).to_string();
                }
                if is_new {
                    Change::Structure
                } else if is_note {
                    Change::Content(rel.to_string())
                } else {
                    Change::Touched
                }
            }
            None => {
                if self.forget_entry(rel) {
                    Change::Structure
                } else {
                    Change::None
                }
            }
        }
    }

    fn forget_entry(&mut self, rel: &str) -> bool {
        let prefix = format!("{rel}/");
        let before = self.files.len() + self.folders.len();
        self.files.retain(|k, _| k != rel && !k.starts_with(&prefix));
        self.folders.retain(|k| k != rel && !k.starts_with(&prefix));
        self.notes.retain(|k, _| k != rel && !k.starts_with(&prefix));
        before != self.files.len() + self.folders.len()
    }

    pub fn forget(&mut self, rel: &str) -> bool {
        let changed = self.forget_entry(rel);
        if changed {
            self.rebuild();
        }
        changed
    }

    pub fn update_note_content(&mut self, rel: &str, content: &str) {
        if let Some(note) = self.notes.get_mut(rel) {
            if note.content == content {
                return;
            }
            note.content = content.to_string();
            note.meta = parse::parse_note(content);
            self.relink(rel);
        }
    }

    pub fn create_note(&mut self, folder: &str, stem: &str, content: &str) -> Result<String> {
        let rel = self.unique_path(folder, stem, ".md");
        self.write_text(&rel, content)?;
        Ok(rel)
    }

    pub fn create_folder(&mut self, parent: &str, name: &str) -> Result<String> {
        let rel = self.unique_path(parent, name, "");
        self.ensure_folder(&rel)?;
        self.generation += 1;
        Ok(rel)
    }

    pub fn delete(&mut self, rel: &str) -> Result<()> {
        let source = self.abs(rel);
        let trash = self.root.join(TRASH_DIR);
        std::fs::create_dir_all(&trash)?;
        let name = name_of(rel).to_string();
        let mut target = trash.join(&name);
        let mut counter = 1;
        while target.exists() {
            target = trash.join(format!("{counter} {name}"));
            counter += 1;
        }
        if std::fs::rename(&source, &target).is_err() {
            if source.is_dir() {
                std::fs::remove_dir_all(&source)?;
            } else {
                std::fs::remove_file(&source)?;
            }
        }
        self.forget(rel);
        Ok(())
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<Vec<String>> {
        let to = normalize(to);
        if to.is_empty() || from == to {
            return Ok(Vec::new());
        }
        if self.exists(&to) && from.to_lowercase() != to.to_lowercase() {
            return Err(VaultError::Exists(to));
        }
        let moved: Vec<(String, String)> = if self.folders.contains(from) {
            let prefix = format!("{from}/");
            self.files
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .map(|k| (k.clone(), format!("{to}/{}", &k[prefix.len()..])))
                .collect()
        } else {
            vec![(from.to_string(), to.clone())]
        };
        let mut rewrites: Vec<(String, Vec<(Link, String)>)> = Vec::new();
        if self.app.always_update_links {
            let mut by_source: HashMap<String, Vec<(Link, String)>> = HashMap::new();
            for (old, new) in &moved {
                for backlink in self.backlinks_of(old) {
                    by_source
                        .entry(backlink.source.clone())
                        .or_default()
                        .push((backlink.link.clone(), new.clone()));
                }
            }
            for (old, new) in &moved {
                if let Some(note) = self.notes.get(old) {
                    for link in &note.meta.links {
                        if link.kind == LinkKind::Markdown
                            && !link.target.is_empty()
                            && let Some(resolved) = self.resolve(&link.target, old)
                        {
                            let resolved_new = moved
                                .iter()
                                .find(|(o, _)| *o == resolved)
                                .map(|(_, n)| n.clone())
                                .unwrap_or(resolved);
                            by_source
                                .entry(new.clone())
                                .or_default()
                                .push((link.clone(), resolved_new));
                        }
                    }
                }
            }
            rewrites = by_source.into_iter().collect();
        }
        self.ensure_folder(parent_of(&to))?;
        std::fs::rename(self.abs(from), self.abs(&to))?;
        let prefix = format!("{from}/");
        let mut files = BTreeMap::new();
        for (key, entry) in std::mem::take(&mut self.files) {
            files.insert(remap(&key, from, &to, &prefix), entry);
        }
        self.files = files;
        self.folders = std::mem::take(&mut self.folders)
            .into_iter()
            .map(|key| remap(&key, from, &to, &prefix))
            .collect();
        let mut notes = HashMap::new();
        for (key, note) in std::mem::take(&mut self.notes) {
            notes.insert(remap(&key, from, &to, &prefix), note);
        }
        self.notes = notes;
        self.rebuild();
        let mut modified = Vec::new();
        for (source, links) in rewrites {
            let source = remap(&source, from, &to, &prefix);
            let Some(note) = self.notes.get(&source) else {
                continue;
            };
            let content = rewrite_links(&note.content, &links, |link, target| {
                self.rewrite_link(link, target, &source)
            });
            if content != note.content {
                self.write_text(&source, &content)?;
                modified.push(source);
            }
        }
        Ok(modified)
    }

    fn rewrite_link(&self, link: &Link, target: &str, from: &str) -> String {
        match link.kind {
            LinkKind::Wiki => {
                let mut inner = self.link_text(target, from);
                if link.target.to_lowercase().ends_with(".md") && target.ends_with(".md") {
                    inner.push_str(".md");
                }
                inner.push_str(&link.subpath);
                if !link.alias.is_empty() {
                    inner.push('|');
                    inner.push_str(&link.alias);
                }
                format!("{}[[{inner}]]", if link.embed { "!" } else { "" })
            }
            LinkKind::Markdown => {
                let path = if link.target.contains('/') || !self.is_unique_name(target) {
                    if self.app.new_link_format == "relative" {
                        relative_path(parent_of(from), target)
                    } else {
                        target.to_string()
                    }
                } else {
                    name_of(target).to_string()
                };
                format!(
                    "{}[{}]({}{})",
                    if link.embed { "!" } else { "" },
                    link.alias,
                    parse::percent_encode_path(&path),
                    parse::percent_encode_path(&link.subpath)
                )
            }
        }
    }

    pub fn daily_target_path(&self, date: chrono::NaiveDate) -> String {
        let name = moment::format_date(date, &self.daily.format);
        join(&normalize(&self.daily.folder), &format!("{name}.md"))
    }

    pub fn daily_note_path(&self, date: chrono::NaiveDate) -> String {
        let target = self.daily_target_path(date);
        if self.files.contains_key(&target) {
            return target;
        }
        let stem = stem_of(&target).to_lowercase();
        self.by_name
            .get(&stem)
            .and_then(|candidates| {
                candidates
                    .iter()
                    .find(|p| p.ends_with(".md") && stem_of(p).to_lowercase() == stem)
            })
            .cloned()
            .unwrap_or(target)
    }

    pub fn remember_daily_config(&self) {
        let _ = config::remember_daily(&self.root, &self.daily);
    }

    pub fn organize_plan(&self, meetings_folder: &str) -> Vec<(String, String)> {
        let daily_folder = normalize(&self.daily.folder);
        let meetings = normalize(meetings_folder);
        let mut plan = Vec::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for path in self.notes_sorted() {
            let parent = parent_of(path);
            let stem = stem_of(path);
            let target = if let Ok(date) = chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d") {
                if !parent.is_empty() && parent != daily_folder {
                    continue;
                }
                self.daily_target_path(date)
            } else if !meetings.is_empty() && parent == meetings {
                let Some(date) = stem
                    .get(..10)
                    .and_then(|prefix| chrono::NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok())
                else {
                    continue;
                };
                join(&dated_folder(&meetings, date), name_of(path))
            } else {
                continue;
            };
            if target == *path || self.exists(&target) || !taken.insert(target.to_lowercase()) {
                continue;
            }
            plan.push((path.clone(), target));
        }
        plan
    }

    pub fn template_files(&self) -> Vec<String> {
        let folder = normalize(&self.templates.folder);
        if folder.is_empty() {
            return Vec::new();
        }
        let prefix = format!("{folder}/");
        self.notes
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn apply_template(&self, template: &str, title: &str) -> String {
        let now = moment::now();
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let Some(end) = rest[start..].find("}}") else {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let token = rest[start + 2..start + end].trim();
            let (name, format) = match token.split_once(':') {
                Some((n, f)) => (n.trim(), Some(f.trim())),
                None => (token, None),
            };
            let replacement = match name.to_lowercase().as_str() {
                "title" => Some(title.to_string()),
                "date" => Some(moment::format(now, format.unwrap_or(&self.templates.date_format))),
                "time" => Some(moment::format(now, format.unwrap_or(&self.templates.time_format))),
                _ => None,
            };
            match replacement {
                Some(value) => out.push_str(&value),
                None => out.push_str(&rest[start..start + end + 2]),
            }
            rest = &rest[start + end + 2..];
        }
        out.push_str(rest);
        out
    }

    pub fn notes_sorted(&self) -> Vec<&String> {
        let mut keys: Vec<&String> = self.notes.keys().collect();
        keys.sort();
        keys
    }

    pub fn tasks(&self, include_done: bool) -> Arc<Vec<Task>> {
        let cached = {
            let memo = self.memo();
            if include_done {
                memo.all_tasks.clone()
            } else {
                memo.open_tasks.clone()
            }
        };
        if let Some(tasks) = cached {
            return tasks;
        }
        let tasks = Arc::new(self.find_tasks(include_done));
        let mut memo = self.memo();
        if include_done {
            memo.all_tasks = Some(tasks.clone());
        } else {
            memo.open_tasks = Some(tasks.clone());
        }
        tasks
    }

    fn find_tasks(&self, include_done: bool) -> Vec<Task> {
        let mut out = Vec::new();
        for path in self.notes_sorted() {
            let note = &self.notes[path];
            for (index, line, kind) in LineScanner::new(&note.content, note.meta.frontmatter_lines) {
                if !matches!(kind, LineKind::Text) {
                    continue;
                }
                let Some(captures) = TASK.captures(line) else {
                    continue;
                };
                let done = &captures[1] != " ";
                if done && !include_done {
                    continue;
                }
                let body = captures[2].trim();
                let due = DUE
                    .captures(body)
                    .and_then(|c| chrono::NaiveDate::parse_from_str(&c[1], "%Y-%m-%d").ok());
                let text = DUE.replace_all(body, "").trim().to_string();
                out.push(Task {
                    path: path.clone(),
                    line: index,
                    text,
                    done,
                    due,
                });
            }
        }
        out
    }

    pub fn recent_files(&self, limit: usize) -> Vec<String> {
        let mut files: Vec<(&String, Option<SystemTime>)> = self.files.iter().map(|(k, e)| (k, e.modified)).collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.1));
        files.into_iter().take(limit).map(|(k, _)| k.clone()).collect()
    }
}

fn remap(key: &str, from: &str, to: &str, prefix: &str) -> String {
    if key == from {
        to.to_string()
    } else if let Some(rest) = key.strip_prefix(prefix) {
        format!("{to}/{rest}")
    } else {
        key.to_string()
    }
}

fn scan_subtree(root: &Path, dir: &Path) -> ScanResult {
    scan_with(root, dir, |_, _| None)
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let begin = start + pos;
        let end = begin + needle.len();
        let before_ok = haystack[..begin]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        let inside_link = haystack[..begin]
            .rfind("[[")
            .is_some_and(|open| !haystack[open..begin].contains("]]"));
        if before_ok && after_ok && !inside_link {
            return true;
        }
        start = begin + needle.len().max(1);
        if start >= haystack.len() {
            break;
        }
    }
    false
}

pub fn relative_path(from_folder: &str, target: &str) -> String {
    let from: Vec<&str> = from_folder.split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = target.split('/').filter(|p| !p.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = std::iter::repeat_n("..".to_string(), from.len() - common).collect();
    parts.extend(to[common..].iter().map(|s| s.to_string()));
    parts.join("/")
}

pub fn rewrite_links(content: &str, links: &[(Link, String)], render: impl Fn(&Link, &str) -> String) -> String {
    let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
    let mut by_line: BTreeMap<usize, Vec<&(Link, String)>> = BTreeMap::new();
    for item in links {
        if item.0.end > item.0.start {
            by_line.entry(item.0.line).or_default().push(item);
        }
    }
    for (line_no, mut items) in by_line {
        let Some(line) = lines.get_mut(line_no) else {
            continue;
        };
        items.sort_by_key(|item| std::cmp::Reverse(item.0.start));
        items.dedup_by(|a, b| a.0.start == b.0.start);
        for (link, target) in items {
            if link.end <= line.len() && line.is_char_boundary(link.start) && line.is_char_boundary(link.end) {
                let replacement = render(link, target);
                line.replace_range(link.start..link.end, &replacement);
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_vault(files: &[(&str, &str)]) -> (PathBuf, Vault) {
        let root = std::env::temp_dir().join(format!(
            "sooth-vault-test-{}-{}",
            std::process::id(),
            files.len() * 7919 + files.iter().map(|f| f.0.len()).sum::<usize>()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for (rel, content) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let vault = Vault::open(root.clone());
        (root, vault)
    }

    fn link_snapshot(vault: &Vault) -> (Vec<String>, Vec<String>) {
        let mut backlinks: Vec<String> = vault
            .backlinks
            .iter()
            .map(|(target, list)| {
                format!(
                    "{target} <- {:?}",
                    list.iter()
                        .map(|b| (&b.source, b.link.line, &b.link.target))
                        .collect::<Vec<_>>()
                )
            })
            .collect();
        backlinks.sort();
        let unresolved = vault
            .unresolved
            .iter()
            .map(|(target, sources)| {
                let mut sources = sources.clone();
                sources.sort();
                format!("{target} <- {sources:?}")
            })
            .collect();
        (backlinks, unresolved)
    }

    #[test]
    fn incremental_relink_matches_a_full_rebuild() {
        let (root, mut vault) = temp_vault(&[
            ("A.md", "[[B]] [[Missing]]\n[[C]]"),
            ("B.md", "[[A]] [[C]] [[C]]"),
            ("C.md", "nothing"),
            ("sub/D.md", "[[../A]] [[Other missing]]"),
        ]);
        let edits = [
            ("A.md", "[[C]]\n[[B]]\n[[New missing]]"),
            ("C.md", "[[A]] [[sub/D]] [[Missing]]"),
            ("B.md", "no links anymore"),
            ("sub/D.md", "[[B]] [[B]] [[New missing]] [[A#Head]]"),
            ("A.md", ""),
        ];
        for (rel, content) in edits {
            vault.update_note_content(rel, content);
            let incremental = link_snapshot(&vault);
            vault.rebuild_links();
            assert_eq!(incremental, link_snapshot(&vault), "after editing {rel}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_refresh_matches_a_full_rebuild() {
        let (root, mut vault) = temp_vault(&[
            ("batch/A.md", "[[B]] [[Gone]]"),
            ("batch/B.md", "[[A]]"),
            ("batch/C.md", "[[A]] [[B]]"),
        ]);
        std::fs::write(root.join("batch/A.md"), "[[C]] [[New]]").unwrap();
        std::fs::write(root.join("batch/New.md"), "[[A]]").unwrap();
        std::fs::remove_file(root.join("batch/B.md")).unwrap();
        let rels: Vec<String> = ["batch/A.md", "batch/New.md", "batch/B.md", "batch/C.md"]
            .iter()
            .map(|r| r.to_string())
            .collect();
        let changed = vault.refresh_many(&rels);
        assert_eq!(changed, vec![true, true, true, false]);
        assert!(vault.notes.contains_key("batch/New.md"));
        assert!(!vault.files.contains_key("batch/B.md"));
        let batch = link_snapshot(&vault);
        vault.rebuild();
        assert_eq!(batch, link_snapshot(&vault));
        std::fs::write(root.join("batch/C.md"), "[[New]] only").unwrap();
        assert_eq!(vault.refresh_many(&["batch/C.md".to_string()]), vec![true]);
        let incremental = link_snapshot(&vault);
        vault.rebuild();
        assert_eq!(incremental, link_snapshot(&vault));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn daily_notes_and_meetings_go_into_dated_folders() {
        let (root, mut vault) = temp_vault(&[
            ("2026-11-27.md", "ontem [[2026-11-27 09.00 Reunião]]"),
            ("Reuniões/2026-11-27 09.00 Reunião.md", "pauta"),
            ("Reuniões/Pauta geral.md", "x"),
            ("Projetos/2026-11-20.md", "not a daily note"),
            ("Diário/2026/11/26/2026-11-26.md", "already there"),
        ]);
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(vault.daily_note_path(day), "Diário/2026/11/28/2026-11-28.md");
        let yesterday = chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        assert_eq!(vault.daily_note_path(yesterday), "2026-11-27.md");
        assert_eq!(dated_folder("Reuniões", day), "Reuniões/2026/11/28");
        let plan = vault.organize_plan("Reuniões");
        assert_eq!(
            plan,
            vec![
                (
                    "2026-11-27.md".to_string(),
                    "Diário/2026/11/27/2026-11-27.md".to_string()
                ),
                (
                    "Reuniões/2026-11-27 09.00 Reunião.md".to_string(),
                    "Reuniões/2026/11/27/2026-11-27 09.00 Reunião.md".to_string()
                ),
            ]
        );
        for (from, to) in &plan {
            vault.rename(from, to).unwrap();
        }
        assert_eq!(vault.daily_note_path(yesterday), "Diário/2026/11/27/2026-11-27.md");
        assert!(
            vault.notes["Diário/2026/11/27/2026-11-27.md"]
                .content
                .contains("[[2026-11-27 09.00 Reunião]]")
        );
        assert!(vault.organize_plan("Reuniões").is_empty());
        vault.remember_daily_config();
        let saved = config::load_daily(&root);
        assert_eq!(saved.folder, "Diário");
        assert_eq!(saved.format, config::DEFAULT_DAILY_FORMAT);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn default_folders_follow_the_synced_subfolder() {
        let (root, _vault) = temp_vault(&[
            (".obsidian/plugins/obsidian-git/data.json", r#"{"basePath": "notas"}"#),
            ("notas/A.md", "x"),
        ]);
        assert_eq!(config::sync_base(&root), "notas");
        assert_eq!(config::under_sync_base(&root, "Reuniões"), "notas/Reuniões");
        assert_eq!(config::under_sync_base(&root, "notas/Reuniões"), "notas/Reuniões");
        let vault = Vault::open(root.clone());
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(vault.daily_note_path(day), "notas/Daily/2026/11/28/2026-11-28.md");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rescan_rereads_only_what_changed() {
        let (root, mut vault) = temp_vault(&[
            ("A.md", "link [[B]]"),
            ("B.md", "# B"),
            ("C.md", "keep"),
            ("rescan-dir/D.md", "x"),
        ]);
        assert!(!vault.rescan());
        let before = vault.generation;
        std::fs::write(root.join("A.md"), "link [[C]] and more").unwrap();
        std::fs::write(root.join("E.md"), "new [[B]]").unwrap();
        std::fs::remove_dir_all(root.join("rescan-dir")).unwrap();
        assert!(vault.rescan());
        assert!(vault.generation > before);
        assert_eq!(vault.notes["A.md"].content, "link [[C]] and more");
        assert!(vault.notes.contains_key("E.md"));
        assert!(!vault.files.contains_key("rescan-dir/D.md"));
        assert!(!vault.folders.contains("rescan-dir"));
        assert_eq!(vault.backlinks_of("C.md")[0].source, "A.md");
        assert_eq!(vault.backlinks_of("B.md")[0].source, "E.md");
        assert_eq!(vault.notes["C.md"].content, "keep");
        assert!(!vault.rescan());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lists_tasks_with_due_dates() {
        let (root, vault) = temp_vault(&[(
            "Tarefas/Lista.md",
            "---\ntags: [x]\n---\n- [ ] Pagar conta 📅 2026-11-26\n- [x] Feita\n```\n- [ ] dentro de código\n```\n  1. [ ] Revisar @{2026-11-28}\n",
        )]);
        let open = vault.tasks(false);
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].text, "Pagar conta");
        assert_eq!(open[0].line, 3);
        assert_eq!(open[0].due, chrono::NaiveDate::from_ymd_opt(2026, 11, 26));
        assert_eq!(open[1].text, "Revisar");
        assert_eq!(open[1].due, chrono::NaiveDate::from_ymd_opt(2026, 11, 28));
        assert_eq!(vault.tasks(true).len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_and_tracks_backlinks() {
        let (root, vault) = temp_vault(&[
            ("A.md", "link to [[B]] and [[sub/C|see c]] and [[Missing]] ![[pic.png]]"),
            ("B.md", "# B\n[[A#x]]"),
            ("sub/C.md", "c"),
            ("assets/pic.png", "png"),
            (".obsidian/app.json", "{}"),
        ]);
        assert_eq!(vault.resolve("B", "A.md").as_deref(), Some("B.md"));
        assert_eq!(vault.resolve("C", "A.md").as_deref(), Some("sub/C.md"));
        assert_eq!(vault.resolve("pic.png", "A.md").as_deref(), Some("assets/pic.png"));
        assert_eq!(vault.backlinks_of("B.md").len(), 1);
        assert_eq!(vault.backlinks_of("A.md").len(), 1);
        assert!(vault.unresolved.contains_key("Missing"));
        assert!(!vault.files.keys().any(|k| k.starts_with(".obsidian")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_updates_links() {
        let (root, mut vault) = temp_vault(&[
            ("One.md", "x [[Two]] y [[Two#H|alias]] z ![[Two]] [md](Two.md)"),
            ("Two.md", "two"),
            ("other/Three.md", "[[Two]]"),
        ]);
        let modified = vault.rename("Two.md", "folder/Deux.md").unwrap();
        assert_eq!(modified.len(), 2);
        let one = std::fs::read_to_string(root.join("One.md")).unwrap();
        assert_eq!(one, "x [[Deux]] y [[Deux#H|alias]] z ![[Deux]] [md](Deux.md)");
        assert_eq!(vault.backlinks_of("folder/Deux.md").len(), 5);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn templates_and_paths() {
        let (root, vault) = temp_vault(&[("n.md", "")]);
        let out = vault.apply_template("# {{title}} {{date:YYYY}} {{unknown}}", "Hello");
        assert!(out.starts_with("# Hello 20"));
        assert!(out.ends_with("{{unknown}}"));
        assert_eq!(relative_path("a/b", "a/c/d.md"), "../c/d.md");
        assert_eq!(normalize("a/./b/../c"), "a/c");
        std::fs::remove_dir_all(root).unwrap();
    }
}
