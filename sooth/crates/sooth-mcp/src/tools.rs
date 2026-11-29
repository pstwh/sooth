use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local, NaiveDate};
use mcp_server::{Handler, ServerInfo, ToolError, ToolResult, flag, int, text, tool};
use regex::Regex;
use serde_json::{Value, json};
use sooth_vault::config::Bookmark;
use sooth_vault::parse::{self, LineKind, LineScanner};
use sooth_vault::{FileKind, Vault};

const RESCAN_AFTER: Duration = Duration::from_secs(2);
const CAPTURE_HEADING: &str = "Capturas";

static TASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(?:[-*+]|\d+[.)])\s+\[(.)\]\s?(.*)$").expect("task regex"));
static DUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:📅\s*|@\{)(\d{4}-\d{2}-\d{2})").expect("due regex"));

pub struct Brain {
    root: PathBuf,
    vault: Vault,
    scanned: Instant,
    propose: bool,
    current_tool: String,
    proposed: Vec<String>,
}

const DIRECT_TOOLS: [&str; 3] = ["remember", "toggle_task", "daily_note"];

fn summary_for(tool: &str) -> &'static str {
    match tool {
        "create_note" => "criar nota",
        "append_to_note" => "acrescentar texto",
        "edit_note" => "editar trecho",
        "set_properties" => "alterar propriedades",
        "edit_drawing" => "editar desenho",
        _ => "editar",
    }
}

pub struct SharedBrain(pub Arc<Mutex<Option<Brain>>>);

impl Handler for SharedBrain {
    fn info(&self) -> ServerInfo {
        let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(brain) => brain.info(),
            None => ServerInfo {
                name: "sooth",
                title: "sooth",
                version: env!("CARGO_PKG_VERSION"),
                instructions: "",
            },
        }
    }

    fn tools(&self) -> Vec<Value> {
        definitions()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(brain) => brain.call_tool(name, arguments),
            None => Err(ToolError::Failed("cofre indisponível".into())),
        }
    }
}

fn fail(message: impl Into<String>) -> ToolError {
    ToolError::Failed(message.into())
}

fn opt_text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

fn opt_int(args: &Value, key: &str, default: i64) -> i64 {
    args.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn iso(time: Option<SystemTime>) -> Value {
    match time {
        Some(time) => Value::String(DateTime::<Local>::from(time).format("%Y-%m-%d %H:%M").to_string()),
        None => Value::Null,
    }
}

fn local_date(time: Option<SystemTime>) -> Option<NaiveDate> {
    time.map(|t| DateTime::<Local>::from(t).date_naive())
}

fn title_of(path: &str) -> String {
    let name = sooth_vault::name_of(path);
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

pub fn safe_rel(input: &str) -> Result<String, ToolError> {
    let raw = input.trim().replace('\\', "/");
    if raw.is_empty() {
        return Err(fail("caminho vazio"));
    }
    let absolute = raw.starts_with('/') || raw.as_bytes().get(1) == Some(&b':');
    if absolute || raw.split('/').any(|part| part == "..") {
        return Err(fail(format!("caminho fora do cofre: {input}")));
    }
    let rel = sooth_vault::normalize(&raw);
    if rel.is_empty() || sooth_vault::is_hidden(&rel) {
        return Err(fail(format!("caminho não permitido: {input}")));
    }
    Ok(rel)
}

fn clean_title(title: &str) -> String {
    title
        .trim()
        .trim_end_matches(".md")
        .replace(['/', '\\', ':', '|', '#', '^', '[', ']', '*', '?', '"', '<', '>'], "-")
}

fn split_subpath(note: &str) -> (String, String) {
    let inner = note
        .trim()
        .trim_start_matches("![[")
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    let inner = inner.split('|').next().unwrap_or(inner);
    match inner.find('#') {
        Some(pos) => (inner[..pos].trim().to_string(), inner[pos..].trim().to_string()),
        None => (inner.trim().to_string(), String::new()),
    }
}

fn yaml_from_json(value: &Value) -> serde_yaml_ng::Value {
    serde_yaml_ng::to_value(value).unwrap_or(serde_yaml_ng::Value::Null)
}

pub fn set_frontmatter(
    content: &str,
    set: &serde_json::Map<String, Value>,
    remove: &[String],
) -> Result<String, ToolError> {
    let (yaml, body) = match parse::split_frontmatter(content) {
        Some((yaml, body, _)) => (yaml.to_string(), body.to_string()),
        None => (String::new(), content.to_string()),
    };
    let mut mapping = if yaml.trim().is_empty() {
        serde_yaml_ng::Mapping::new()
    } else {
        match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&yaml) {
            Ok(serde_yaml_ng::Value::Mapping(map)) => map,
            Ok(serde_yaml_ng::Value::Null) => serde_yaml_ng::Mapping::new(),
            _ => return Err(fail("o frontmatter desta nota não é YAML válido")),
        }
    };
    for key in remove {
        mapping.remove(serde_yaml_ng::Value::String(key.clone()));
    }
    for (key, value) in set {
        mapping.insert(serde_yaml_ng::Value::String(key.clone()), yaml_from_json(value));
    }
    if mapping.is_empty() {
        return Ok(body);
    }
    let rendered =
        serde_yaml_ng::to_string(&serde_yaml_ng::Value::Mapping(mapping)).map_err(|e| fail(e.to_string()))?;
    Ok(format!("---\n{rendered}---\n{body}"))
}

pub fn append_under_heading(content: &str, heading: &str, text: &str) -> String {
    let wanted = heading.trim().trim_start_matches('#').trim();
    let level = heading.trim().chars().take_while(|c| *c == '#').count().clamp(1, 6);
    let level = if heading.trim().starts_with('#') { level } else { 2 };
    let meta = parse::parse_note(content);
    let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
    if let Some((start, end)) = parse::section_range(content, &meta, &format!("#{wanted}")) {
        let mut insert_at = end.min(lines.len());
        while insert_at > start + 1 && lines.get(insert_at - 1).is_some_and(|l| l.trim().is_empty()) {
            insert_at -= 1;
        }
        let block: Vec<String> = text.trim_end().split('\n').map(str::to_string).collect();
        let needs_gap = end < lines.len() && !lines.get(insert_at).is_some_and(|l| l.trim().is_empty());
        let mut insertion = block;
        if needs_gap {
            insertion.push(String::new());
        }
        lines.splice(insert_at..insert_at, insertion);
        return lines.join("\n");
    }
    let mut out = content.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&format!("{} {wanted}\n{}\n", "#".repeat(level), text.trim_end()));
    out
}

fn append_end(content: &str, text: &str) -> String {
    let mut out = content.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(text.trim_end());
    out.push('\n');
    out
}

fn transcript_lines(content: &str, audio_name: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with("> [!transcript]") && l.contains(audio_name))
        .or_else(|| {
            let embed = lines.iter().position(|l| l.contains(audio_name))?;
            lines[embed + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with("> [!transcript]"))
                .map(|offset| embed + 1 + offset)
        })?;
    let mut out = Vec::new();
    for line in &lines[start + 1..] {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('>') {
            break;
        }
        let body = trimmed.trim_start_matches('>');
        out.push(body.strip_prefix(' ').unwrap_or(body).to_string());
    }
    Some(out.join("\n"))
}

pub fn definitions() -> Vec<Value> {
    let note = json!({"type": "string", "description": "note path relative to the vault, or its name/alias like a wikilink (\"Project X\", \"Folder/Note\", \"[[Note#Heading]]\")"});
    let drawing = json!({"type": "string", "description": "path or name of an Excalidraw drawing (.excalidraw.md or .excalidraw)"});
    vec![
        tool(
            "read_drawing",
            "Read an Excalidraw drawing as a list of elements: id, type, position, size, text or label (text inside a shape), colors, and for arrows the ids they connect (from/to). Use it before editing a drawing.",
            json!({"drawing": drawing}),
            &["drawing"],
        ),
        tool(
            "edit_drawing",
            "Change an Excalidraw drawing with high level operations, applied in order: {op:'add', type:'rectangle'|'ellipse'|'diamond'|'text', x, y, width?, height?, label? (text centered inside the shape) or text (for type text), strokeColor?, backgroundColor?, strokeStyle?('solid'|'dashed'|'dotted'), ref? (a name later operations can use instead of the id)}; {op:'connect', from, to (ids or refs), label?, arrowType?('sharp'|'round'|'elbow'), strokeStyle?, endArrowhead?('arrow'|'triangle'|'bar'|'dot'|null)}; {op:'update', id, x?, y?, width?, height?, label?/text?, strokeColor?, backgroundColor?} (connected arrows follow); {op:'delete', id}. Coordinates are in drawing units; read the drawing first and place new shapes near related ones without overlapping. Set create:true to start a new drawing at that path.",
            json!({
                "drawing": drawing,
                "operations": {"type": "array", "items": {"type": "object"}},
                "create": {"type": "boolean"}
            }),
            &["drawing", "operations"],
        ),
        tool(
            "vault_info",
            "Overview of the vault: name, counts, top-level folders, daily notes and templates configuration, most used tags and the most recently edited notes. Call it first to orient yourself.",
            json!({}),
            &[],
        ),
        tool(
            "search_notes",
            "Full-text search across all notes with Obsidian syntax: words (all must match), \"exact phrase\", -exclude, tag:#tag (or #tag), path:folder, file:name. Returns matching notes with line numbers and text.",
            json!({
                "query": {"type": "string"},
                "limit": {"type": "integer", "description": "max notes (default 20)"}
            }),
            &["query"],
        ),
        tool(
            "read_note",
            "Read a note: frontmatter properties, tags, headings, full Markdown content (or only one section), outgoing links (resolved or not yet created) and backlinks with the line that mentions it.",
            json!({
                "note": note,
                "section": {"type": "string", "description": "optional \"#Heading\" or \"#^block-id\" to return only that section"}
            }),
            &["note"],
        ),
        tool(
            "list_notes",
            "List notes, optionally inside a folder or with a tag.",
            json!({
                "folder": {"type": "string"},
                "tag": {"type": "string", "description": "tag without #; nested tags included"},
                "sort": {"type": "string", "enum": ["recent", "name", "created"], "description": "default recent"},
                "limit": {"type": "integer", "description": "default 50"},
                "offset": {"type": "integer"}
            }),
            &[],
        ),
        tool(
            "recent_activity",
            "Notes created or edited in the last days, grouped by day, plus the daily notes of the period. Use it to recall what the user has been working on.",
            json!({"days": {"type": "integer", "description": "default 7"}}),
            &[],
        ),
        tool(
            "related_notes",
            "Knowledge-graph neighborhood of a note: linked notes up to a depth (outgoing links and backlinks), notes sharing tags ranked by overlap, and unlinked mentions of its name.",
            json!({"note": note, "depth": {"type": "integer", "description": "1 to 3 (default 1)"}}),
            &["note"],
        ),
        tool(
            "list_tags",
            "All tags with how many notes use them.",
            json!({"prefix": {"type": "string", "description": "only tags starting with this (without #)"}}),
            &[],
        ),
        tool(
            "notes_with_tag",
            "Notes that have a tag (frontmatter or inline), including nested tags (tag/subtag).",
            json!({"tag": {"type": "string"}}),
            &["tag"],
        ),
        tool(
            "create_note",
            "Create a new note. Fails if a note with that name already exists in the folder. Link it to related notes with [[wikilinks]] in the content.",
            json!({
                "title": {"type": "string", "description": "note name without .md"},
                "folder": {"type": "string", "description": "default: the vault's new-note folder"},
                "content": {"type": "string", "description": "Markdown body"},
                "properties": {"type": "object", "description": "frontmatter properties, e.g. {\"tags\": [\"projeto\"], \"status\": \"ativo\"}"},
                "template": {"type": "string", "description": "name of a note in the templates folder; {{title}}, {{date}} and {{time}} are filled"}
            }),
            &["title"],
        ),
        tool(
            "append_to_note",
            "Append Markdown to a note, at the end or at the end of a heading's section (the heading is created at the end if missing). Safest way to add information.",
            json!({
                "note": note,
                "text": {"type": "string"},
                "heading": {"type": "string", "description": "e.g. \"Ideias\" or \"### Decisões\""}
            }),
            &["note", "text"],
        ),
        tool(
            "edit_note",
            "Replace an exact piece of text in a note. old_text must appear exactly once unless replace_all is true. Read the note first.",
            json!({
                "note": note,
                "old_text": {"type": "string"},
                "new_text": {"type": "string"},
                "replace_all": {"type": "boolean"}
            }),
            &["note", "old_text", "new_text"],
        ),
        tool(
            "set_properties",
            "Set or remove YAML frontmatter properties of a note, keeping other properties and the body.",
            json!({
                "note": note,
                "properties": {"type": "object"},
                "remove": {"type": "array", "items": {"type": "string"}}
            }),
            &["note"],
        ),
        tool(
            "rename_note",
            "Rename or move a note. Every link to it in the vault is updated.",
            json!({"note": note, "new_path": {"type": "string", "description": "new vault-relative path, e.g. \"Projetos/Novo nome.md\""}}),
            &["note", "new_path"],
        ),
        tool(
            "daily_note",
            "Get the daily note of a day (today by default), creating it from the daily template when missing.",
            json!({
                "date": {"type": "string", "description": "YYYY-MM-DD (default today)"},
                "create": {"type": "boolean", "description": "default true"}
            }),
            &[],
        ),
        tool(
            "remember",
            "Quick capture into the user's second brain: appends \"- HH:mm text #tags\" under \"## Capturas\" in the daily note. Use it whenever the user asks you to remember, note down or save something (an idea, a decision, a fact, a to-do) and there is no better existing note for it.",
            json!({
                "text": {"type": "string"},
                "tags": {"type": "array", "items": {"type": "string"}},
                "date": {"type": "string", "description": "YYYY-MM-DD (default today)"}
            }),
            &["text"],
        ),
        tool(
            "list_tasks",
            "Markdown tasks (- [ ] / - [x]) across the vault with note, line, text and due date (📅 YYYY-MM-DD or @{YYYY-MM-DD}).",
            json!({
                "status": {"type": "string", "enum": ["open", "done", "all"], "description": "default open"},
                "path": {"type": "string", "description": "only notes under this path"},
                "tag": {"type": "string", "description": "only tasks whose text or note has this tag"},
                "limit": {"type": "integer", "description": "default 100"}
            }),
            &[],
        ),
        tool(
            "toggle_task",
            "Check or uncheck a task by note and line number (as returned by list_tasks).",
            json!({"note": note, "line": {"type": "integer", "description": "1-based line"}, "done": {"type": "boolean", "description": "omit to toggle"}}),
            &["note", "line"],
        ),
        tool(
            "list_recordings",
            "Meeting and voice recordings, newest first: id, title, date, duration, the note that links them, whether they were transcribed and how many screenshots were captured. Audio and screenshots live outside the vault; transcripts are in the notes.",
            json!({"limit": {"type": "integer", "description": "default 30"}}),
            &[],
        ),
        tool(
            "get_transcript",
            "Transcript text of a recording, with [mm:ss] stamps.",
            json!({"audio": {"type": "string", "description": "recording id from list_recordings (e.g. \"20261126-143000\"), a sooth://recording/<id> link, or an audio file name in the vault"}}),
            &["audio"],
        ),
        tool(
            "time_report",
            "What the user worked on, day by day: time tracked on kanban cards (board, card, project, minutes, first and last time) and the recordings of each day. Use it to summarize a period or to prepare timesheet entries.",
            json!({"from": {"type": "string", "description": "YYYY-MM-DD, default today"}, "to": {"type": "string", "description": "YYYY-MM-DD, default same as from"}}),
            &[],
        ),
        tool(
            "work_context",
            "Everything known about what the user did, day by day (max 62 days): time tracked on kanban cards, recordings with a transcript excerpt, hours already on Timesheet and timesheet drafts, and notes last edited that day. Best starting point to describe a period or prepare timesheet entries.",
            json!({
                "from": {"type": "string", "description": "YYYY-MM-DD, default today"},
                "to": {"type": "string", "description": "YYYY-MM-DD, default same as from"},
                "excerpt_chars": {"type": "integer", "description": "transcript excerpt per recording, default 600, 0 disables"}
            }),
            &[],
        ),
        tool(
            "timesheet_projects",
            "Timesheet projects known to sooth (cached from the Timesheet page), the user's favorite projects first, plus the work window. Use the ids in create_timesheet_draft.",
            json!({"query": {"type": "string", "description": "filter by project or client name"}}),
            &[],
        ),
        tool(
            "list_timesheet_drafts",
            "Timesheet drafts staged in sooth for the user to review on the Horas (Timesheet) page, plus what is already on Timesheet for those days (from sooth's cache).",
            json!({"from": {"type": "string", "description": "YYYY-MM-DD, default today"}, "to": {"type": "string", "description": "YYYY-MM-DD, default same as from"}}),
            &[],
        ),
        tool(
            "create_timesheet_draft",
            "Stage an Timesheet time entry as a draft in sooth. Nothing is sent to Timesheet: the user reviews and sends it from the Horas page. Rejects slots outside the work window or overlapping entries already on Timesheet or other drafts; omit start to place it in the first free slot of the day. Description style: short human summary, then technical detail.",
            json!({
                "date": {"type": "string", "description": "YYYY-MM-DD"},
                "minutes": {"type": "integer"},
                "project": {"type": "string", "description": "project id or name from timesheet_projects"},
                "description": {"type": "string"},
                "start": {"type": "string", "description": "HH:MM, optional"}
            }),
            &["date", "minutes", "project", "description"],
        ),
        tool(
            "delete_timesheet_draft",
            "Remove a timesheet draft by id (from list_timesheet_drafts).",
            json!({"id": {"type": "string"}}),
            &["id"],
        ),
        tool(
            "recording_screens",
            "Screenshots captured during a recording (only when the screen changed), with their time offset and absolute file path (WebP). Open the paths with your image/file reading tool to see what was on screen; match the offsets with the [mm:ss] stamps of get_transcript.",
            json!({"id": {"type": "string", "description": "recording id from list_recordings or a sooth://recording/<id> link"}, "limit": {"type": "integer", "description": "default 40, evenly spread over the recording"}}),
            &["id"],
        ),
        tool(
            "list_bookmarks",
            "The user's bookmarked notes, folders and searches.",
            json!({}),
            &[],
        ),
        tool(
            "unresolved_links",
            "Links to notes that don't exist yet, with the notes that mention them: pending ideas and topics.",
            json!({"limit": {"type": "integer", "description": "default 50"}}),
            &[],
        ),
    ]
}

impl Brain {
    pub fn open(root: PathBuf) -> Self {
        Self {
            vault: Vault::open(root.clone()),
            root,
            scanned: Instant::now(),
            propose: std::env::var("SOOTH_MCP_PROPOSE").is_ok_and(|v| v == "1"),
            current_tool: String::new(),
            proposed: Vec::new(),
        }
    }

    fn fresh(&mut self) -> &mut Vault {
        if self.scanned.elapsed() > RESCAN_AFTER {
            self.vault = Vault::open(self.root.clone());
            self.scanned = Instant::now();
        }
        &mut self.vault
    }

    fn resolve_note(&self, note: &str) -> Result<(String, String), ToolError> {
        let (target, subpath) = split_subpath(note);
        if target.is_empty() {
            return Err(fail("nota não informada"));
        }
        let vault = &self.vault;
        let normalized = sooth_vault::normalize(&target);
        for candidate in [normalized.clone(), format!("{normalized}.md")] {
            if vault.notes.contains_key(&candidate) {
                return Ok((candidate, subpath));
            }
        }
        if let Some(path) = vault.resolve(&target, "").filter(|p| vault.notes.contains_key(p)) {
            return Ok((path, subpath));
        }
        let lower = target.to_lowercase();
        let mut by_alias: Vec<&String> = vault
            .notes
            .iter()
            .filter(|(_, n)| n.meta.aliases.iter().any(|a| a.to_lowercase() == lower))
            .map(|(p, _)| p)
            .collect();
        by_alias.sort();
        if let Some(path) = by_alias.first() {
            return Ok(((*path).clone(), subpath));
        }
        Err(fail(format!("nota não encontrada: {target} (use search_notes)")))
    }

    fn read_current(&self, path: &str) -> Result<String, ToolError> {
        if self.propose
            && !DIRECT_TOOLS.contains(&self.current_tool.as_str())
            && let Some(pending) = sooth_vault::proposals::for_path(&self.root, path)
        {
            return Ok(pending.content);
        }
        if let Ok(text) = std::fs::read_to_string(self.vault.abs(path)) {
            return Ok(text);
        }
        self.vault.read_text(path).map_err(|e| fail(e.to_string()))
    }

    fn write_note(&mut self, path: &str, content: &str) -> Result<(), ToolError> {
        let path = safe_rel(path)?;
        if self.propose && !DIRECT_TOOLS.contains(&self.current_tool.as_str()) {
            let kind = if path.ends_with(".excalidraw.md") || path.ends_with(".excalidraw") {
                "drawing"
            } else {
                "note"
            };
            let base = std::fs::read_to_string(self.vault.abs(&path)).ok();
            if base.as_deref() == Some(content) {
                return Ok(());
            }
            let summary = summary_for(&self.current_tool);
            sooth_vault::proposals::propose(&self.root, &path, kind, summary, base, content.to_string())
                .map_err(|e| fail(e.to_string()))?;
            self.proposed.push(path);
            return Ok(());
        }
        self.vault.write_text(&path, content).map_err(|e| fail(e.to_string()))
    }

    fn drawing_path(&self, input: &str, create: bool) -> Result<String, ToolError> {
        let raw = input.trim().trim_start_matches("[[").trim_end_matches("]]");
        let normalized = sooth_vault::normalize(raw);
        let candidates = [
            normalized.clone(),
            format!("{normalized}.md"),
            format!("{normalized}.excalidraw.md"),
            format!("{normalized}.excalidraw"),
        ];
        for candidate in &candidates {
            if (candidate.ends_with(".excalidraw.md") || candidate.ends_with(".excalidraw"))
                && self.vault.files.contains_key(candidate)
            {
                return Ok(candidate.clone());
            }
        }
        if let Some(found) = self
            .vault
            .resolve(raw, "")
            .filter(|p| p.ends_with(".excalidraw.md") || p.ends_with(".excalidraw"))
        {
            return Ok(found);
        }
        let wanted = normalized
            .trim_end_matches(".md")
            .trim_end_matches(".excalidraw")
            .to_lowercase();
        let mut matches: Vec<&String> = self
            .vault
            .files
            .keys()
            .filter(|p| p.ends_with(".excalidraw.md") || p.ends_with(".excalidraw"))
            .filter(|p| {
                let stem = p.trim_end_matches(".md").trim_end_matches(".excalidraw").to_lowercase();
                stem == wanted || stem.ends_with(&format!("/{wanted}"))
            })
            .collect();
        matches.sort_by_key(|p| p.len());
        if let Some(found) = matches.first() {
            return Ok((*found).clone());
        }
        if create {
            let path = if normalized.ends_with(".excalidraw.md") || normalized.ends_with(".excalidraw") {
                normalized
            } else {
                format!("{normalized}.excalidraw.md")
            };
            return safe_rel(&path);
        }
        Err(fail(format!("desenho não encontrado: {input}")))
    }

    fn load_drawing(&self, path: &str) -> Result<(excalidraw_format::document::Document, bool), ToolError> {
        let format = excalidraw_format::document::Format::for_path(std::path::Path::new(path));
        match self.read_current(path) {
            Ok(text) => {
                let compressed = text.contains("```compressed-json");
                excalidraw_format::document::Document::parse(&text, format)
                    .map(|d| (d, compressed))
                    .map_err(fail)
            }
            Err(_) => Ok((excalidraw_format::document::Document::empty(format), true)),
        }
    }

    fn read_drawing(&mut self, args: &Value) -> ToolResult {
        let path = self.drawing_path(text(args, "drawing")?, false)?;
        let (document, _) = self.load_drawing(&path)?;
        let mut summary = crate::drawing::summarize(&document);
        if let Some(object) = summary.as_object_mut() {
            object.insert("path".into(), json!(path));
        }
        Ok(summary)
    }

    fn edit_drawing(&mut self, args: &Value) -> ToolResult {
        let create = flag(args, "create", false);
        let path = self.drawing_path(text(args, "drawing")?, create)?;
        let operations = args
            .get("operations")
            .and_then(Value::as_array)
            .ok_or_else(|| fail("informe operations"))?;
        let (mut document, compressed) = self.load_drawing(&path)?;
        let result = crate::drawing::apply(&mut document, operations).map_err(fail)?;
        let content = document.serialize(compressed);
        self.write_note(&path, &content)?;
        let mut result = result;
        if let Some(object) = result.as_object_mut() {
            object.insert("path".into(), json!(path));
        }
        Ok(result)
    }

    pub fn call_tool(&mut self, name: &str, args: &Value) -> ToolResult {
        self.fresh();
        self.current_tool = name.to_string();
        self.proposed.clear();
        let result = self.dispatch(name, args);
        if self.proposed.is_empty() {
            return result;
        }
        result.map(|mut value| {
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "pending_approval".into(),
                    json!("A mudança virou uma sugestão: o usuário vê a prévia no sooth e aprova ou reprova. Ainda não foi aplicada ao arquivo; novas edições no mesmo arquivo continuam a partir dela."),
                );
            }
            value
        })
    }

    fn dispatch(&mut self, name: &str, args: &Value) -> ToolResult {
        match name {
            "read_drawing" => self.read_drawing(args),
            "edit_drawing" => self.edit_drawing(args),
            "vault_info" => self.vault_info(),
            "search_notes" => self.search_notes(args),
            "read_note" => self.read_note(args),
            "list_notes" => self.list_notes(args),
            "recent_activity" => self.recent_activity(args),
            "related_notes" => self.related_notes(args),
            "list_tags" => self.list_tags(args),
            "notes_with_tag" => self.notes_with_tag(args),
            "create_note" => self.create_note(args),
            "append_to_note" => self.append_to_note(args),
            "edit_note" => self.edit_note(args),
            "set_properties" => self.set_properties(args),
            "rename_note" => self.rename_note(args),
            "daily_note" => self.daily_note(args),
            "remember" => self.remember(args),
            "list_tasks" => self.list_tasks(args),
            "toggle_task" => self.toggle_task(args),
            "list_recordings" => self.list_recordings(args),
            "get_transcript" => self.get_transcript(args),
            "recording_screens" => self.recording_screens(args),
            "time_report" => self.time_report(args),
            "work_context" => self.work_context(args),
            "timesheet_projects" => self.timesheet_projects(args),
            "list_timesheet_drafts" => self.list_timesheet_drafts(args),
            "create_timesheet_draft" => self.create_timesheet_draft(args),
            "delete_timesheet_draft" => self.delete_timesheet_draft(args),
            "list_bookmarks" => self.list_bookmarks(),
            "unresolved_links" => self.unresolved_links(args),
            _ => Err(ToolError::Unknown),
        }
    }

    fn recent_notes(&self, limit: usize) -> Vec<String> {
        let mut notes: Vec<(&String, Option<SystemTime>)> = self
            .vault
            .notes
            .keys()
            .map(|p| (p, self.vault.files.get(p).and_then(|f| f.modified)))
            .collect();
        notes.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        notes.into_iter().take(limit).map(|(p, _)| p.clone()).collect()
    }

    fn vault_info(&self) -> ToolResult {
        let vault = &self.vault;
        let folders: Vec<&String> = vault.folders.iter().filter(|f| !f.contains('/')).collect();
        let mut tags: Vec<(String, usize)> = vault.tags().into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        tags.truncate(30);
        Ok(json!({
            "name": vault.name(),
            "root": vault.root.to_string_lossy(),
            "notes": vault.notes.len(),
            "files": vault.files.len(),
            "top_level_folders": folders,
            "daily_notes": {"folder": vault.daily.folder, "format": vault.daily.format, "template": vault.daily.template},
            "templates_folder": vault.templates.folder,
            "new_note_folder": vault.new_note_folder(None),
            "top_tags": tags.into_iter().map(|(t, c)| json!({"tag": t, "notes": c})).collect::<Vec<_>>(),
            "recent_notes": self.recent_notes(10),
        }))
    }

    fn search_notes(&self, args: &Value) -> ToolResult {
        let query = text(args, "query")?;
        let limit = opt_int(args, "limit", 20).clamp(1, 200) as usize;
        let hits = self.vault.search(query, limit);
        Ok(json!({
            "query": query,
            "count": hits.len(),
            "results": hits.iter().map(|hit| json!({
                "path": hit.path,
                "title": title_of(&hit.path),
                "total_matches": hit.total,
                "name_match": hit.name_match,
                "matches": hit.lines.iter().map(|l| json!({
                    "line": l.line + 1,
                    "text": l.text.trim().chars().take(300).collect::<String>(),
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }))
    }

    fn read_note(&self, args: &Value) -> ToolResult {
        let (path, mut subpath) = self.resolve_note(text(args, "note")?)?;
        if let Some(section) = opt_text(args, "section") {
            subpath = if section.starts_with('#') {
                section.to_string()
            } else {
                format!("#{section}")
            };
        }
        let vault = &self.vault;
        let note = vault.notes.get(&path).ok_or_else(|| fail("nota não encontrada"))?;
        let content = if subpath.is_empty() {
            note.content.clone()
        } else {
            let (start, end) = parse::section_range(&note.content, &note.meta, &subpath)
                .ok_or_else(|| fail(format!("seção {subpath} não encontrada em {path}")))?;
            note.content
                .lines()
                .skip(start)
                .take(end - start)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let outgoing: Vec<Value> = vault
            .outgoing(&path)
            .into_iter()
            .map(|(link, resolved)| {
                json!({
                    "target": format!("{}{}", link.target, link.subpath),
                    "resolved": resolved,
                    "embed": link.embed,
                    "line": link.line + 1,
                })
            })
            .collect();
        let backlinks: Vec<Value> = vault
            .backlinks_of(&path)
            .iter()
            .take(50)
            .map(|b| {
                let line = vault
                    .notes
                    .get(&b.source)
                    .and_then(|n| n.content.lines().nth(b.link.line))
                    .unwrap_or_default();
                json!({"source": b.source, "line": b.link.line + 1, "text": line.trim().chars().take(240).collect::<String>()})
            })
            .collect();
        let entry = vault.files.get(&path);
        Ok(json!({
            "path": path,
            "title": title_of(&path),
            "section": if subpath.is_empty() { Value::Null } else { Value::String(subpath) },
            "properties": note.meta.frontmatter.clone().unwrap_or(Value::Null),
            "aliases": note.meta.aliases,
            "tags": note.meta.tag_names(),
            "headings": note.meta.headings.iter().map(|h| json!({"level": h.level, "text": h.text, "line": h.line + 1})).collect::<Vec<_>>(),
            "content": content,
            "words": note.meta.words,
            "tasks": {"open": note.meta.tasks_total - note.meta.tasks_done, "done": note.meta.tasks_done},
            "modified": iso(entry.and_then(|e| e.modified)),
            "created": iso(entry.and_then(|e| e.created)),
            "outgoing_links": outgoing,
            "backlinks": backlinks,
        }))
    }

    fn list_notes(&self, args: &Value) -> ToolResult {
        let vault = &self.vault;
        let mut paths: Vec<String> = match opt_text(args, "tag") {
            Some(tag) => vault.notes_with_tag(tag),
            None => vault.notes.keys().cloned().collect(),
        };
        if let Some(folder) = opt_text(args, "folder") {
            let folder = sooth_vault::normalize(folder);
            let prefix = format!("{folder}/");
            paths.retain(|p| folder.is_empty() || p.starts_with(&prefix));
        }
        let modified = |p: &String| vault.files.get(p).and_then(|f| f.modified);
        let created = |p: &String| vault.files.get(p).and_then(|f| f.created);
        match opt_text(args, "sort").unwrap_or("recent") {
            "name" => paths.sort_by_key(|p| p.to_lowercase()),
            "created" => paths.sort_by_key(|p| std::cmp::Reverse(created(p))),
            _ => paths.sort_by_key(|p| std::cmp::Reverse(modified(p))),
        }
        let total = paths.len();
        let offset = opt_int(args, "offset", 0).max(0) as usize;
        let limit = opt_int(args, "limit", 50).clamp(1, 500) as usize;
        let page: Vec<Value> = paths
            .iter()
            .skip(offset)
            .take(limit)
            .map(|p| {
                json!({
                    "path": p,
                    "title": title_of(p),
                    "modified": iso(modified(p)),
                    "tags": vault.notes.get(p).map(|n| n.meta.tag_names()).unwrap_or_default(),
                })
            })
            .collect();
        Ok(json!({"total": total, "offset": offset, "notes": page}))
    }

    fn recent_activity(&self, args: &Value) -> ToolResult {
        let days = opt_int(args, "days", 7).clamp(1, 90);
        let today = Local::now().date_naive();
        let since = today - chrono::Duration::days(days - 1);
        let vault = &self.vault;
        let mut by_day: BTreeMap<NaiveDate, Vec<Value>> = BTreeMap::new();
        for path in vault.notes.keys() {
            let Some(entry) = vault.files.get(path) else {
                continue;
            };
            let modified = local_date(entry.modified);
            let created = local_date(entry.created);
            let day = match (modified, created) {
                (Some(m), _) if m >= since => m,
                (_, Some(c)) if c >= since => c,
                _ => continue,
            };
            by_day.entry(day).or_default().push(json!({
                "path": path,
                "title": title_of(path),
                "created": created.is_some_and(|c| c >= since && c == day),
                "modified": iso(entry.modified),
            }));
        }
        let mut daily = Vec::new();
        let mut date = since;
        while date <= today {
            let path = vault.daily_note_path(date);
            if vault.notes.contains_key(&path) {
                daily.push(json!({"date": date.to_string(), "path": path}));
            }
            date += chrono::Duration::days(1);
        }
        Ok(json!({
            "since": since.to_string(),
            "days": by_day.into_iter().rev().map(|(day, notes)| json!({"date": day.to_string(), "notes": notes})).collect::<Vec<_>>(),
            "daily_notes": daily,
        }))
    }

    fn related_notes(&self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let depth = opt_int(args, "depth", 1).clamp(1, 3) as usize;
        let vault = &self.vault;
        let neighbors = |p: &str| -> Vec<(String, &'static str)> {
            let mut out: Vec<(String, &'static str)> = vault
                .outgoing(p)
                .into_iter()
                .filter_map(|(_, r)| r.filter(|r| vault.notes.contains_key(r)).map(|r| (r, "links_to")))
                .collect();
            out.extend(vault.backlinks_of(p).iter().map(|b| (b.source.clone(), "linked_from")));
            out
        };
        let mut seen: HashMap<String, (usize, &'static str)> = HashMap::new();
        seen.insert(path.clone(), (0, "self"));
        let mut queue = VecDeque::from([(path.clone(), 0usize)]);
        while let Some((current, distance)) = queue.pop_front() {
            if distance >= depth {
                continue;
            }
            for (next, relation) in neighbors(&current) {
                if !seen.contains_key(&next) {
                    seen.insert(next.clone(), (distance + 1, relation));
                    queue.push_back((next, distance + 1));
                }
            }
        }
        let mut linked: Vec<(String, usize, &'static str)> = seen
            .into_iter()
            .filter(|(p, _)| *p != path)
            .map(|(p, (d, r))| (p, d, r))
            .collect();
        linked.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        let tags: HashSet<String> = vault
            .notes
            .get(&path)
            .map(|n| n.meta.tag_names().into_iter().collect())
            .unwrap_or_default();
        let mut shared: Vec<(String, Vec<String>)> = vault
            .notes
            .iter()
            .filter(|(p, _)| **p != path)
            .filter_map(|(p, n)| {
                let common: Vec<String> = n.meta.tag_names().into_iter().filter(|t| tags.contains(t)).collect();
                (!common.is_empty()).then(|| (p.clone(), common))
            })
            .collect();
        shared.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        shared.truncate(15);
        let mentions = vault.unlinked_mentions(&path, 10);
        Ok(json!({
            "note": path,
            "linked": linked.iter().map(|(p, d, r)| json!({"path": p, "distance": d, "relation": r})).collect::<Vec<_>>(),
            "shared_tags": shared.iter().map(|(p, t)| json!({"path": p, "tags": t})).collect::<Vec<_>>(),
            "unlinked_mentions": mentions.iter().map(|(p, l, t)| json!({"path": p, "line": l + 1, "text": t})).collect::<Vec<_>>(),
        }))
    }

    fn list_tags(&self, args: &Value) -> ToolResult {
        let prefix = opt_text(args, "prefix").map(|p| p.trim_start_matches('#').to_lowercase());
        let tags: Vec<Value> = self
            .vault
            .tags()
            .into_iter()
            .filter(|(t, _)| prefix.as_ref().is_none_or(|p| t.to_lowercase().starts_with(p)))
            .map(|(t, c)| json!({"tag": t, "notes": c}))
            .collect();
        Ok(json!({"count": tags.len(), "tags": tags}))
    }

    fn notes_with_tag(&self, args: &Value) -> ToolResult {
        let tag = text(args, "tag")?;
        let notes = self.vault.notes_with_tag(tag);
        Ok(json!({"tag": tag.trim_start_matches('#'), "notes": notes}))
    }

    fn create_note(&mut self, args: &Value) -> ToolResult {
        let title = clean_title(text(args, "title")?);
        if title.is_empty() {
            return Err(fail("título vazio"));
        }
        let folder = match opt_text(args, "folder") {
            Some(folder) => safe_rel(folder)?,
            None => self.vault.new_note_folder(None),
        };
        let path = sooth_vault::join(&folder, &format!("{title}.md"));
        safe_rel(&path)?;
        if self.vault.exists(&path) || self.vault.abs(&path).exists() {
            return Err(fail(format!(
                "já existe uma nota em {path}; use append_to_note ou edit_note"
            )));
        }
        let mut body = String::new();
        if let Some(template) = opt_text(args, "template") {
            let templates = sooth_vault::normalize(&self.vault.templates.folder);
            let candidate = sooth_vault::join(&templates, &format!("{}.md", template.trim_end_matches(".md")));
            let template_path = if self.vault.notes.contains_key(&candidate) {
                candidate
            } else {
                self.vault
                    .resolve(template, "")
                    .ok_or_else(|| fail(format!("modelo não encontrado: {template}")))?
            };
            let raw = self.vault.read_text(&template_path).map_err(|e| fail(e.to_string()))?;
            body.push_str(&self.vault.apply_template(&raw, &title));
        }
        if let Some(content) = args.get("content").and_then(Value::as_str) {
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            body.push_str(content);
        }
        if !body.ends_with('\n') {
            body.push('\n');
        }
        let content = match args.get("properties").and_then(Value::as_object) {
            Some(properties) if !properties.is_empty() => set_frontmatter(&body, properties, &[])?,
            _ => body,
        };
        self.write_note(&path, &content)?;
        let link = self.vault.make_link(&path, "", "", "", false);
        Ok(json!({"created": path, "link": link}))
    }

    fn append_to_note(&mut self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let addition = text(args, "text")?;
        let content = self.read_current(&path)?;
        let updated = match opt_text(args, "heading") {
            Some(heading) => append_under_heading(&content, heading, addition),
            None => append_end(&content, addition),
        };
        self.write_note(&path, &updated)?;
        Ok(json!({"updated": path, "heading": opt_text(args, "heading")}))
    }

    fn edit_note(&mut self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let old_text = text(args, "old_text")?;
        let new_text = text(args, "new_text")?;
        if old_text.is_empty() {
            return Err(fail("old_text vazio"));
        }
        let content = self.read_current(&path)?;
        let count = content.matches(old_text).count();
        if count == 0 {
            return Err(fail(
                "old_text não encontrado na nota; leia a nota com read_note e copie o trecho exato",
            ));
        }
        let replace_all = flag(args, "replace_all", false);
        if count > 1 && !replace_all {
            return Err(fail(format!(
                "old_text aparece {count} vezes; inclua mais contexto ou use replace_all"
            )));
        }
        let updated = if replace_all {
            content.replace(old_text, new_text)
        } else {
            content.replacen(old_text, new_text, 1)
        };
        self.write_note(&path, &updated)?;
        Ok(json!({"updated": path, "replacements": if replace_all { count } else { 1 }}))
    }

    fn set_properties(&mut self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let empty = serde_json::Map::new();
        let properties = args.get("properties").and_then(Value::as_object).unwrap_or(&empty);
        let remove: Vec<String> = args
            .get("remove")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if properties.is_empty() && remove.is_empty() {
            return Err(fail("informe properties ou remove"));
        }
        let content = self.read_current(&path)?;
        let updated = set_frontmatter(&content, properties, &remove)?;
        self.write_note(&path, &updated)?;
        let meta = parse::parse_note(&updated);
        Ok(json!({"updated": path, "properties": meta.frontmatter.unwrap_or(Value::Null)}))
    }

    fn rename_note(&mut self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let mut target = safe_rel(text(args, "new_path")?)?;
        if !target.ends_with(".md") {
            target.push_str(".md");
        }
        let modified = self.vault.rename(&path, &target).map_err(|e| fail(e.to_string()))?;
        Ok(json!({"renamed": path, "to": target, "links_updated_in": modified}))
    }

    fn parse_day(args: &Value) -> Result<NaiveDate, ToolError> {
        match opt_text(args, "date") {
            Some(date) => NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
                .map_err(|_| fail(format!("data inválida: {date} (use YYYY-MM-DD)"))),
            None => Ok(Local::now().date_naive()),
        }
    }

    fn ensure_daily(&mut self, date: NaiveDate) -> Result<(String, bool), ToolError> {
        let path = self.vault.daily_note_path(date);
        if self.vault.notes.contains_key(&path) {
            return Ok((path, false));
        }
        let template_path = self.vault.daily.template.trim().to_string();
        let template = if template_path.is_empty() {
            String::new()
        } else {
            let rel = self
                .vault
                .resolve(&template_path, "")
                .unwrap_or_else(|| format!("{}.md", sooth_vault::normalize(&template_path)));
            self.vault.read_text(&rel).unwrap_or_default()
        };
        let content = self.vault.apply_template(&template, &title_of(&path));
        self.write_note(&path, &content)?;
        Ok((path, true))
    }

    fn daily_note(&mut self, args: &Value) -> ToolResult {
        let date = Self::parse_day(args)?;
        let create = flag(args, "create", true);
        let path = self.vault.daily_note_path(date);
        if !self.vault.notes.contains_key(&path) && !create {
            return Ok(json!({"date": date.to_string(), "path": path, "exists": false}));
        }
        let (path, created) = self.ensure_daily(date)?;
        let content = self.read_current(&path)?;
        Ok(json!({"date": date.to_string(), "path": path, "created": created, "content": content}))
    }

    fn remember(&mut self, args: &Value) -> ToolResult {
        let note = text(args, "text")?.trim().replace('\n', " ");
        if note.is_empty() {
            return Err(fail("texto vazio"));
        }
        let date = Self::parse_day(args)?;
        let tags: Vec<String> = args
            .get("tags")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(|t| format!("#{}", t.trim().trim_start_matches('#').replace(' ', "-")))
                    .filter(|t| t.len() > 1)
                    .collect()
            })
            .unwrap_or_default();
        let (path, created) = self.ensure_daily(date)?;
        let mut line = format!("- {} {note}", Local::now().format("%H:%M"));
        if !tags.is_empty() {
            line.push(' ');
            line.push_str(&tags.join(" "));
        }
        let content = self.read_current(&path)?;
        let updated = append_under_heading(&content, &format!("## {CAPTURE_HEADING}"), &line);
        self.write_note(&path, &updated)?;
        Ok(json!({"saved_in": path, "heading": CAPTURE_HEADING, "line": line, "daily_note_created": created}))
    }

    fn list_tasks(&self, args: &Value) -> ToolResult {
        let status = opt_text(args, "status").unwrap_or("open");
        let path_filter = opt_text(args, "path").map(sooth_vault::normalize);
        let tag = opt_text(args, "tag").map(|t| t.trim_start_matches('#').to_lowercase());
        let limit = opt_int(args, "limit", 100).clamp(1, 1000) as usize;
        let mut tasks = Vec::new();
        let mut total = 0usize;
        for path in self.vault.notes_sorted() {
            if path_filter.as_ref().is_some_and(|p| !path.starts_with(p.as_str())) {
                continue;
            }
            let note = &self.vault.notes[path];
            let note_has_tag = tag.as_ref().is_some_and(|t| {
                note.meta
                    .tag_names()
                    .iter()
                    .any(|n| n.to_lowercase() == *t || n.to_lowercase().starts_with(&format!("{t}/")))
            });
            for (index, line, kind) in LineScanner::new(&note.content, note.meta.frontmatter_lines) {
                if !matches!(kind, LineKind::Text) {
                    continue;
                }
                let Some(captures) = TASK.captures(line) else {
                    continue;
                };
                let done = &captures[2] != " ";
                let wanted = match status {
                    "done" => done,
                    "all" => true,
                    _ => !done,
                };
                if !wanted {
                    continue;
                }
                let body = captures[3].trim().to_string();
                if let Some(t) = &tag
                    && !note_has_tag
                    && !body.to_lowercase().contains(&format!("#{t}"))
                {
                    continue;
                }
                total += 1;
                if tasks.len() >= limit {
                    continue;
                }
                let due = DUE.captures(&body).map(|c| c[1].to_string());
                tasks.push(json!({
                    "path": path,
                    "line": index + 1,
                    "text": body,
                    "done": done,
                    "due": due,
                }));
            }
        }
        Ok(json!({"total": total, "tasks": tasks}))
    }

    fn toggle_task(&mut self, args: &Value) -> ToolResult {
        let (path, _) = self.resolve_note(text(args, "note")?)?;
        let line_no = int(args, "line")?;
        if line_no < 1 {
            return Err(fail("line começa em 1"));
        }
        let content = self.read_current(&path)?;
        let mut lines: Vec<String> = content.split('\n').map(str::to_string).collect();
        let index = (line_no - 1) as usize;
        let line = lines.get_mut(index).ok_or_else(|| fail("linha fora da nota"))?;
        let captures = TASK.captures(line).ok_or_else(|| fail("essa linha não é uma tarefa"))?;
        let mark = captures.get(2).ok_or_else(|| fail("tarefa inválida"))?;
        let currently = mark.as_str() != " ";
        let done = args.get("done").and_then(Value::as_bool).unwrap_or(!currently);
        let range = mark.range();
        line.replace_range(range, if done { "x" } else { " " });
        let text_after = line.clone();
        self.write_note(&path, &lines.join("\n"))?;
        Ok(json!({"path": path, "line": line_no, "done": done, "text": text_after.trim()}))
    }

    fn embedding_notes(&self, audio: &str) -> Vec<String> {
        let mut notes: Vec<String> = self
            .vault
            .backlinks_of(audio)
            .iter()
            .map(|b| b.source.clone())
            .collect();
        notes.sort();
        notes.dedup();
        notes
    }

    fn notes_linking_session(&self, id: &str) -> Vec<String> {
        let needle = format!("{}{id}", sooth_recordings::LINK_PREFIX);
        let mut notes: Vec<String> = self
            .vault
            .notes
            .iter()
            .filter(|(_, n)| n.content.contains(&needle))
            .map(|(path, _)| path.clone())
            .collect();
        notes.sort();
        notes
    }

    fn session_json(&self, session: &sooth_recordings::Session) -> Value {
        json!({
            "id": session.id,
            "title": session.title,
            "started_at": session.started_at,
            "duration_min": session.minutes(),
            "origin": if session.origin == "auto" { "meeting" } else { "manual" },
            "notes": self.notes_linking_session(&session.id),
            "transcribed": session.transcript.is_some(),
            "screenshots": session.frames.len(),
            "audio_on_this_computer": session.has_media(),
            "card": session.card,
            "project": session.project,
        })
    }

    fn list_recordings(&self, args: &Value) -> ToolResult {
        let limit = opt_int(args, "limit", 30).clamp(1, 500) as usize;
        let sessions = sooth_recordings::list_for(&self.vault.root);
        let mut audios: Vec<(&String, &sooth_vault::FileEntry)> = self
            .vault
            .files
            .iter()
            .filter(|(_, e)| e.kind == FileKind::Audio)
            .collect();
        audios.sort_by_key(|(_, e)| std::cmp::Reverse(e.modified));
        let total = sessions.len() + audios.len();
        let mut recordings: Vec<Value> = sessions.iter().take(limit).map(|s| self.session_json(s)).collect();
        let legacy: Vec<Value> = audios
            .into_iter()
            .take(limit.saturating_sub(recordings.len()))
            .map(|(path, entry)| {
                let name = sooth_vault::name_of(path);
                let notes = self.embedding_notes(path);
                let transcribed = notes.iter().any(|n| {
                    self.vault
                        .notes
                        .get(n)
                        .is_some_and(|note| transcript_lines(&note.content, name).is_some())
                });
                json!({
                    "path": path,
                    "modified": iso(entry.modified),
                    "size_kb": entry.size / 1024,
                    "notes": notes,
                    "transcribed": transcribed,
                })
            })
            .collect();
        recordings.extend(legacy);
        Ok(json!({"total": total, "recordings": recordings}))
    }

    fn get_transcript(&self, args: &Value) -> ToolResult {
        let audio = text(args, "audio")?;
        let id = sooth_recordings::id_from_url(audio.trim()).unwrap_or_else(|| audio.trim().to_string());
        if let Some(session) = sooth_recordings::load(&id).filter(|s| s.belongs_to(&self.vault.root)) {
            let transcript = session.transcript_text().or_else(|| {
                let needle = format!("{}{}", sooth_recordings::LINK_PREFIX, session.id);
                self.notes_linking_session(&session.id).iter().find_map(|note| {
                    let content = &self.vault.notes.get(note)?.content;
                    let line = content.lines().position(|l| l.contains(&needle))?;
                    sooth_recordings::extract_transcript(content, line)
                })
            });
            return match transcript {
                Some(transcript) => Ok(json!({
                    "recording": self.session_json(&session),
                    "markers": session.markers.iter().map(|m| json!({"at_ms": m.at_ms, "label": m.label})).collect::<Vec<_>>(),
                    "transcript": transcript,
                })),
                None => Err(fail(format!(
                    "a gravação {} ainda não foi transcrita (transcreva pelo app sooth em Gravações)",
                    session.id
                ))),
            };
        }
        let target = audio.trim().trim_start_matches("![[").trim_end_matches("]]");
        let path = if self.vault.files.contains_key(target) {
            target.to_string()
        } else {
            self.vault
                .resolve(target, "")
                .ok_or_else(|| fail(format!("gravação não encontrada: {target}")))?
        };
        let name = sooth_vault::name_of(&path).to_string();
        for note in self.embedding_notes(&path) {
            if let Some(content) = self.vault.notes.get(&note).map(|n| n.content.as_str())
                && let Some(transcript) = transcript_lines(content, &name)
            {
                return Ok(json!({"audio": path, "note": note, "transcript": transcript}));
            }
        }
        Err(fail(format!(
            "{name} ainda não foi transcrita (transcreva pelo app sooth em Gravações)"
        )))
    }

    fn time_report(&self, args: &Value) -> ToolResult {
        let (first, last) = Self::date_range(args)?;
        let mut periods = sooth_time::read_range(&self.vault.root, first, last);
        if let Some(active) = sooth_time::active(&self.vault.root) {
            periods.push(active.into_period(Local::now()));
        }
        let sessions = sooth_recordings::list_for(&self.vault.root);
        let mut days = Vec::new();
        let mut total = 0;
        let mut day = first;
        while day <= last {
            let items = sooth_time::day_summary(&periods, day);
            let minutes: i64 = items.iter().map(|i| i.minutes).sum();
            total += minutes;
            let recordings: Vec<Value> = sessions
                .iter()
                .filter(|s| s.started().is_some_and(|d| d.date_naive() == day))
                .map(|s| self.session_json(s))
                .collect();
            if minutes > 0 || !recordings.is_empty() {
                days.push(json!({
                    "date": day.format("%Y-%m-%d").to_string(),
                    "minutes": minutes,
                    "cards": items.iter().map(|i| json!({
                        "board": i.board,
                        "card": i.title,
                        "project": i.project,
                        "minutes": i.minutes,
                        "from": i.first.map(|t| t.format("%H:%M").to_string()),
                        "until": i.last.map(|t| t.format("%H:%M").to_string()),
                    })).collect::<Vec<_>>(),
                    "recordings": recordings,
                }));
            }
            day = match day.succ_opt() {
                Some(next) => next,
                None => break,
            };
        }
        Ok(json!({
            "from": first.format("%Y-%m-%d").to_string(),
            "to": last.format("%Y-%m-%d").to_string(),
            "total_minutes": total,
            "days": days,
        }))
    }

    fn work_context(&self, args: &Value) -> ToolResult {
        let (first, last) = Self::date_range(args)?;
        if (last - first).num_days() > 61 {
            return Err(fail("intervalo inválido (máximo de 62 dias)"));
        }
        let excerpt = opt_int(args, "excerpt_chars", 600).max(0) as usize;
        let mut periods = sooth_time::read_range(&self.vault.root, first, last);
        if let Some(active) = sooth_time::active(&self.vault.root) {
            periods.push(active.into_period(Local::now()));
        }
        let sessions = sooth_recordings::list_for(&self.vault.root);
        let cache = sooth_timesheet::Cache::load();
        let drafts = sooth_timesheet::load_drafts(&self.vault.root);
        let mut days = Vec::new();
        let mut day = first;
        while day <= last {
            let items = sooth_time::day_summary(&periods, day);
            let minutes: i64 = items.iter().map(|i| i.minutes).sum();
            let recordings: Vec<Value> = sessions
                .iter()
                .filter(|s| s.started().is_some_and(|d| d.date_naive() == day))
                .map(|s| {
                    let mut value = self.session_json(s);
                    if excerpt > 0
                        && let Some(text) = s.transcript_text()
                    {
                        value["transcript_excerpt"] = json!(text.chars().take(excerpt).collect::<String>());
                    }
                    value["from"] = json!(s.started().map(|t| t.format("%H:%M").to_string()));
                    value
                })
                .collect();
            let timesheet: Vec<Value> = cache
                .entries_between(day, day)
                .iter()
                .map(|e| json!({"start": e.start, "end": e.end, "project": e.project, "description": e.description}))
                .collect();
            let day_drafts: Vec<Value> = drafts
                .iter()
                .filter(|d| d.day() == day)
                .map(|d| json!({"id": d.id, "start": d.start, "end": d.end(), "project": d.project_name, "description": d.description}))
                .collect();
            let mut edited: Vec<(&String, SystemTime)> = self
                .vault
                .notes
                .keys()
                .filter_map(|path| {
                    let modified = self.vault.files.get(path)?.modified?;
                    (local_date(Some(modified)) == Some(day)).then_some((path, modified))
                })
                .collect();
            edited.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
            let notes: Vec<&String> = edited.into_iter().take(20).map(|(path, _)| path).collect();
            let empty =
                minutes == 0 && recordings.is_empty() && timesheet.is_empty() && day_drafts.is_empty() && notes.is_empty();
            if !empty {
                days.push(json!({
                    "date": day.format("%Y-%m-%d").to_string(),
                    "weekday": day.format("%A").to_string(),
                    "tracked_minutes": minutes,
                    "cards": items.iter().map(|i| json!({
                        "board": i.board,
                        "card": i.title,
                        "project": i.project,
                        "minutes": i.minutes,
                        "from": i.first.map(|t| t.format("%H:%M").to_string()),
                        "until": i.last.map(|t| t.format("%H:%M").to_string()),
                    })).collect::<Vec<_>>(),
                    "recordings": recordings,
                    "on_timesheet": timesheet,
                    "timesheet_drafts": day_drafts,
                    "notes_last_edited": notes,
                }));
            }
            day = match day.succ_opt() {
                Some(next) => next,
                None => break,
            };
        }
        Ok(json!({
            "from": first.format("%Y-%m-%d").to_string(),
            "to": last.format("%Y-%m-%d").to_string(),
            "work_window": sooth_timesheet::work_window_text(),
            "days": days,
        }))
    }

    fn date_range(args: &Value) -> Result<(NaiveDate, NaiveDate), ToolError> {
        let parse = |key: &str| -> Result<Option<NaiveDate>, ToolError> {
            match opt_text(args, key) {
                Some(value) => NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
                    .map(Some)
                    .map_err(|_| fail(format!("data inválida em {key}: use AAAA-MM-DD"))),
                None => Ok(None),
            }
        };
        let first = parse("from")?.unwrap_or_else(|| Local::now().date_naive());
        let last = parse("to")?.unwrap_or(first);
        if last < first || (last - first).num_days() > 92 {
            return Err(fail("intervalo inválido (máximo de 93 dias)"));
        }
        Ok((first, last))
    }

    fn timesheet_projects(&self, args: &Value) -> ToolResult {
        let cache = sooth_timesheet::Cache::load();
        let settings = sooth_timesheet::load_settings(&self.vault.root);
        let query = opt_text(args, "query").unwrap_or("").to_lowercase();
        let mut projects: Vec<&sooth_timesheet::CatalogProject> = cache
            .projects
            .iter()
            .filter(|p| query.is_empty() || p.label().to_lowercase().contains(&query))
            .collect();
        projects.sort_by_key(|p| (!settings.favorites.contains(&p.id), p.label()));
        if cache.projects.is_empty() {
            return Err(fail(
                "nenhum projeto do Timesheet em cache: abra a página Horas (Timesheet) no sooth e entre no Timesheet",
            ));
        }
        Ok(json!({
            "work_window": sooth_timesheet::work_window_text(),
            "projects": projects.iter().take(200).map(|p| json!({
                "id": p.id,
                "name": p.name,
                "client": p.client_name,
                "favorite": settings.favorites.contains(&p.id),
            })).collect::<Vec<_>>(),
        }))
    }

    fn list_timesheet_drafts(&self, args: &Value) -> ToolResult {
        let (first, last) = Self::date_range(args)?;
        let cache = sooth_timesheet::Cache::load();
        let drafts: Vec<Value> = sooth_timesheet::load_drafts(&self.vault.root)
            .into_iter()
            .filter(|d| d.day() >= first && d.day() <= last)
            .map(|d| {
                json!({
                    "id": d.id,
                    "date": d.day().format("%Y-%m-%d").to_string(),
                    "start": d.start,
                    "end": d.end(),
                    "minutes": d.minutes,
                    "project": d.project_name,
                    "client": d.client_name,
                    "description": d.description,
                    "created_by": d.created_by,
                    "failed": d.failed,
                })
            })
            .collect();
        let entries: Vec<Value> = cache
            .entries_between(first, last)
            .iter()
            .map(|e| {
                json!({
                    "date": e.date.format("%Y-%m-%d").to_string(),
                    "start": e.start,
                    "end": e.end,
                    "project": e.project,
                    "client": e.client,
                    "description": e.description,
                })
            })
            .collect();
        Ok(json!({"drafts": drafts, "on_timesheet": entries}))
    }

    fn create_timesheet_draft(&self, args: &Value) -> ToolResult {
        let date = NaiveDate::parse_from_str(text(args, "date")?.trim(), "%Y-%m-%d")
            .map_err(|_| fail("data inválida: use AAAA-MM-DD"))?;
        let minutes = opt_int(args, "minutes", 0);
        if !(5..=720).contains(&minutes) {
            return Err(fail("minutes deve estar entre 5 e 720"));
        }
        let minutes = minutes as u32;
        let description = text(args, "description")?.trim().to_string();
        if description.is_empty() {
            return Err(fail("descrição vazia"));
        }
        let cache = sooth_timesheet::Cache::load();
        let project = sooth_timesheet::resolve_project(&cache.projects, text(args, "project")?).map_err(fail)?;
        let drafts = sooth_timesheet::load_drafts(&self.vault.root);
        let taken = sooth_timesheet::occupied(date, &cache.entries, &drafts, None, None);
        let windows = sooth_timesheet::work_windows();
        let start = match opt_text(args, "start") {
            Some(start) => {
                let start = sooth_timesheet::parse_clock(start).ok_or_else(|| fail("start inválido: use HH:MM"))?;
                if let Some(problem) = sooth_timesheet::conflict(&windows, &taken, start, minutes) {
                    return Err(fail(problem));
                }
                start
            }
            None => sooth_timesheet::first_free_slot(&windows, &taken, minutes)
                .ok_or_else(|| fail(format!("{date}: sem horário livre na janela de trabalho")))?,
        };
        let draft = sooth_timesheet::Draft {
            id: sooth_timesheet::new_draft_id(),
            date: Some(date),
            start: Some(sooth_timesheet::clock(start)),
            minutes,
            description,
            project_id: Some(project.id),
            client_id: Some(project.client_id),
            project_name: project.name.clone(),
            client_name: project.client_name.clone(),
            created_by: "assistente".into(),
            created_at: Local::now().to_rfc3339(),
            failed: None,
            source: None,
        };
        sooth_timesheet::save_draft(&self.vault.root, &draft).map_err(|e| fail(e.to_string()))?;
        Ok(json!({
            "id": draft.id,
            "date": date.format("%Y-%m-%d").to_string(),
            "start": draft.start,
            "end": draft.end(),
            "project": project.label(),
            "note": "rascunho salvo; o usuário revisa e envia pela página Horas (Timesheet) do sooth",
        }))
    }

    fn delete_timesheet_draft(&self, args: &Value) -> ToolResult {
        let id = text(args, "id")?;
        match sooth_timesheet::delete_draft(&self.vault.root, id.trim()) {
            Ok(true) => Ok(json!({"deleted": id})),
            Ok(false) => Err(fail(format!("rascunho {id} não encontrado"))),
            Err(err) => Err(fail(err.to_string())),
        }
    }

    fn recording_screens(&self, args: &Value) -> ToolResult {
        let raw = text(args, "id")?;
        let id = sooth_recordings::id_from_url(raw.trim()).unwrap_or_else(|| raw.trim().to_string());
        let session = sooth_recordings::load(&id)
            .filter(|s| s.belongs_to(&self.vault.root))
            .ok_or_else(|| fail(format!("gravação não encontrada: {id}")))?;
        let limit = opt_int(args, "limit", 40).clamp(1, 500) as usize;
        let available: Vec<&sooth_recordings::Frame> = session
            .frames
            .iter()
            .filter(|f| session.frame_path(f).exists())
            .collect();
        let step = available.len().div_ceil(limit).max(1);
        let frames: Vec<Value> = available
            .iter()
            .step_by(step)
            .map(|f| {
                let seconds = f.at_ms / 1000;
                json!({
                    "at": format!("{:02}:{:02}", seconds / 60, seconds % 60),
                    "at_ms": f.at_ms,
                    "screen": f.screen,
                    "path": session.frame_path(f).to_string_lossy(),
                })
            })
            .collect();
        Ok(json!({
            "recording": self.session_json(&session),
            "total": available.len(),
            "frames": frames,
        }))
    }

    fn list_bookmarks(&self) -> ToolResult {
        let items: Vec<Value> = sooth_vault::config::load_bookmarks(&self.vault.root)
            .iter()
            .map(|value| {
                let bookmark = Bookmark::from_value(value);
                json!({
                    "type": value.get("type").cloned().unwrap_or(Value::Null),
                    "title": bookmark.title(),
                    "path": bookmark.path(),
                    "query": value.get("query").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        Ok(json!({"bookmarks": items}))
    }

    fn unresolved_links(&self, args: &Value) -> ToolResult {
        let limit = opt_int(args, "limit", 50).clamp(1, 1000) as usize;
        let mut items: Vec<(&String, &Vec<String>)> = self.vault.unresolved.iter().collect();
        items.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
        Ok(json!({
            "total": items.len(),
            "links": items.into_iter().take(limit).map(|(t, s)| json!({"target": t, "mentioned_in": s})).collect::<Vec<_>>(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(files: &[(&str, &str)]) -> (PathBuf, Brain) {
        let root = std::env::temp_dir().join(format!(
            "sooth-mcp-test-{}-{}",
            std::process::id(),
            files.iter().map(|f| f.0.len() + f.1.len()).sum::<usize>()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for (rel, content) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let brain = Brain::open(root.clone());
        (root, brain)
    }

    fn ok(brain: &mut Brain, name: &str, args: Value) -> Value {
        match brain.call_tool(name, &args) {
            Ok(value) => value,
            Err(ToolError::Failed(message)) => panic!("{name} failed: {message}"),
            Err(ToolError::Unknown) => panic!("{name} unknown"),
        }
    }

    fn err(brain: &mut Brain, name: &str, args: Value) -> String {
        match brain.call_tool(name, &args) {
            Err(ToolError::Failed(message)) => message,
            _ => panic!("{name} should fail"),
        }
    }

    #[test]
    fn resolves_by_name_alias_and_reads_sections() {
        let (root, mut brain) = vault(&[
            (
                "Projetos/Sooth.md",
                "---\naliases: [Verdade]\ntags: [projeto]\n---\n# Sooth\nlink [[Ideias]]\n## Plano\npasso 1\n## Outro\nx\n",
            ),
            (
                "Ideias.md",
                "ver [[Sooth]]\n- [ ] fazer algo 📅 2026-12-01\n- [x] feito\n",
            ),
        ]);
        let note = ok(&mut brain, "read_note", json!({"note": "Sooth"}));
        assert_eq!(note["path"], "Projetos/Sooth.md");
        assert_eq!(note["backlinks"][0]["source"], "Ideias.md");
        let alias = ok(&mut brain, "read_note", json!({"note": "[[Verdade]]"}));
        assert_eq!(alias["path"], "Projetos/Sooth.md");
        let section = ok(&mut brain, "read_note", json!({"note": "Sooth#Plano"}));
        assert_eq!(section["content"], "## Plano\npasso 1");
        let tasks = ok(&mut brain, "list_tasks", json!({}));
        assert_eq!(tasks["total"], 1);
        assert_eq!(tasks["tasks"][0]["due"], "2026-12-01");
        assert_eq!(tasks["tasks"][0]["line"], 2);
        let all = ok(&mut brain, "list_tasks", json!({"status": "all"}));
        assert_eq!(all["total"], 2);
        ok(&mut brain, "toggle_task", json!({"note": "Ideias", "line": 2}));
        let open = ok(&mut brain, "list_tasks", json!({}));
        assert_eq!(open["total"], 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn appends_under_existing_and_new_headings() {
        let content = "# A\n\n## Ideias\n- um\n\n## Outra\ntexto\n";
        let updated = append_under_heading(content, "Ideias", "- dois");
        assert_eq!(updated, "# A\n\n## Ideias\n- um\n- dois\n\n## Outra\ntexto\n");
        let created = append_under_heading("# A\ncorpo\n", "Novo", "linha");
        assert_eq!(created, "# A\ncorpo\n\n## Novo\nlinha\n");
        let last = append_under_heading("## Fim\n- a\n", "Fim", "- b");
        assert_eq!(last, "## Fim\n- a\n- b\n");
    }

    #[test]
    fn edit_requires_unique_match_and_properties_roundtrip() {
        let (root, mut brain) = vault(&[("Nota.md", "---\nstatus: rascunho\ncor: azul\n---\nabc abc\n")]);
        let message = err(
            &mut brain,
            "edit_note",
            json!({"note": "Nota", "old_text": "abc", "new_text": "x"}),
        );
        assert!(message.contains("2 vezes"));
        ok(
            &mut brain,
            "edit_note",
            json!({"note": "Nota", "old_text": "abc abc", "new_text": "abc def"}),
        );
        let result = ok(
            &mut brain,
            "set_properties",
            json!({"note": "Nota", "properties": {"status": "pronto", "tags": ["a", "b"]}, "remove": ["cor"]}),
        );
        assert_eq!(result["properties"]["status"], "pronto");
        assert_eq!(result["properties"]["tags"], json!(["a", "b"]));
        assert!(result["properties"].get("cor").is_none());
        let text = std::fs::read_to_string(root.join("Nota.md")).unwrap();
        assert!(text.ends_with("---\nabc def\n"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn remember_creates_daily_note_section() {
        let (root, mut brain) = vault(&[
            (
                ".obsidian/daily-notes.json",
                "{\"folder\":\"Diário\",\"format\":\"YYYY-MM-DD\"}",
            ),
            ("Outra.md", "x"),
        ]);
        let first = ok(
            &mut brain,
            "remember",
            json!({"text": "comprar café", "tags": ["casa"], "date": "2026-11-26"}),
        );
        assert_eq!(first["saved_in"], "Diário/2026-11-26.md");
        ok(
            &mut brain,
            "remember",
            json!({"text": "ligar pro João", "date": "2026-11-26"}),
        );
        let content = std::fs::read_to_string(root.join("Diário/2026-11-26.md")).unwrap();
        assert!(content.contains("## Capturas\n- "));
        assert!(content.contains("comprar café #casa"));
        assert_eq!(content.matches("## Capturas").count(), 1);
        let second = content.find("ligar pro João").unwrap();
        assert!(second > content.find("comprar café").unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_note_refuses_existing_and_unsafe_paths() {
        let (root, mut brain) = vault(&[("Existe.md", "x")]);
        let created = ok(
            &mut brain,
            "create_note",
            json!({"title": "Nova ideia", "folder": "Ideias", "content": "ver [[Existe]]", "properties": {"tags": ["ideia"]}}),
        );
        assert_eq!(created["created"], "Ideias/Nova ideia.md");
        let text = std::fs::read_to_string(root.join("Ideias/Nova ideia.md")).unwrap();
        assert!(text.starts_with("---\ntags:\n- ideia\n---\nver [[Existe]]"));
        assert!(err(&mut brain, "create_note", json!({"title": "Existe"})).contains("já existe"));
        assert!(err(&mut brain, "create_note", json!({"title": "x", "folder": "../fora"})).contains("fora do cofre"));
        assert!(err(&mut brain, "create_note", json!({"title": "x", "folder": "/etc"})).contains("fora do cofre"));
        assert!(err(&mut brain, "create_note", json!({"title": "x", "folder": ".obsidian"})).contains("não permitido"));
        assert!(
            err(
                &mut brain,
                "rename_note",
                json!({"note": "Existe", "new_path": "../x.md"})
            )
            .contains("fora do cofre")
        );
        assert!(!root.parent().unwrap().join("fora").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transcripts_and_recordings() {
        let (root, mut brain) = vault(&[
            (
                "Reunião.md",
                "# R\n![[Recording 1.ogg]]\n> [!transcript]- Transcrição · Recording 1.ogg\n> [00:00] olá\n> [00:03] tchau\n\nfim\n",
            ),
            ("Assets/Recording 1.ogg", "OggS"),
            ("Assets/Recording 2.ogg", "OggS"),
        ]);
        let list = ok(&mut brain, "list_recordings", json!({}));
        assert_eq!(list["total"], 2);
        let transcript = ok(&mut brain, "get_transcript", json!({"audio": "Recording 1.ogg"}));
        assert_eq!(transcript["transcript"], "[00:00] olá\n[00:03] tchau");
        assert!(err(&mut brain, "get_transcript", json!({"audio": "Recording 2.ogg"})).contains("ainda não"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stages_timesheet_drafts() {
        let (root, mut brain) = vault(&[("Nota.md", "x")]);
        let cache_home = root.join("cache-home");
        unsafe { std::env::set_var("XDG_CACHE_HOME", &cache_home) };
        let cache = sooth_timesheet::Cache {
            projects: vec![sooth_timesheet::CatalogProject {
                id: 7,
                name: "Plataforma de dados".into(),
                client_id: 70,
                client_name: "Cliente".into(),
            }],
            ..Default::default()
        };
        cache.save().unwrap();
        let projects = ok(&mut brain, "timesheet_projects", json!({}));
        assert_eq!(projects["projects"][0]["id"], 7);
        let created = ok(
            &mut brain,
            "create_timesheet_draft",
            json!({"date": "2026-11-26", "minutes": 60, "project": "dados", "description": "Pipeline: ingestão", "start": "09:00"}),
        );
        assert_eq!(created["end"], "10:00");
        assert!(
            err(
                &mut brain,
                "create_timesheet_draft",
                json!({"date": "2026-11-26", "minutes": 30, "project": "7", "description": "x", "start": "09:30"}),
            )
            .contains("conflito")
        );
        let listed = ok(&mut brain, "list_timesheet_drafts", json!({"from": "2026-11-26"}));
        assert_eq!(listed["drafts"][0]["created_by"], "assistente");
        let id = listed["drafts"][0]["id"].as_str().unwrap().to_string();
        ok(&mut brain, "delete_timesheet_draft", json!({"id": id}));
        assert!(sooth_timesheet::load_drafts(&root).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recordings_outside_the_vault() {
        let (root, mut brain) = vault(&[(
            "Reuniões/Daily.md",
            "# Daily\n[Gravação](sooth://recording/20261127-090000)\n> [!transcript]- T\n> [00:01] da nota\n",
        )]);
        let store = root.join("recordings-store");
        unsafe { std::env::set_var("SOOTH_RECORDINGS_DIR", &store) };
        let started = chrono::Local::now();
        let mut session = sooth_recordings::Session::new("20261127-090000", "auto", started);
        session.vault = Some(root.to_string_lossy().to_string());
        session.duration_ms = 90_000;
        session.frames = vec![sooth_recordings::Frame {
            at_ms: 61_000,
            file: "frames/a.webp".into(),
            ..Default::default()
        }];
        sooth_recordings::save(&session).unwrap();
        std::fs::create_dir_all(store.join("20261127-090000/frames")).unwrap();
        std::fs::write(store.join("20261127-090000/frames/a.webp"), "RIFF").unwrap();
        let list = ok(&mut brain, "list_recordings", json!({}));
        assert_eq!(list["recordings"][0]["id"], "20261127-090000");
        assert_eq!(list["recordings"][0]["notes"][0], "Reuniões/Daily.md");
        assert_eq!(list["recordings"][0]["screenshots"], 1);
        let from_note = ok(&mut brain, "get_transcript", json!({"audio": "20261127-090000"}));
        assert_eq!(from_note["transcript"], "[00:01] da nota");
        std::fs::write(store.join("20261127-090000/transcript.md"), "[00:01] do arquivo").unwrap();
        let mut stored = sooth_recordings::load("20261127-090000").unwrap();
        stored.transcript = Some("transcript.md".into());
        sooth_recordings::save(&stored).unwrap();
        let from_file = ok(
            &mut brain,
            "get_transcript",
            json!({"audio": "sooth://recording/20261127-090000"}),
        );
        assert_eq!(from_file["transcript"], "[00:01] do arquivo");
        sooth_time::append(
            &root,
            &sooth_time::Period {
                board: "Quadro.md".into(),
                card: "s1".into(),
                title: "Pipeline".into(),
                project: Some("dados".into()),
                start: started.to_rfc3339(),
                end: (started + chrono::Duration::minutes(50)).to_rfc3339(),
                source: None,
            },
        )
        .unwrap();
        let day = started.format("%Y-%m-%d").to_string();
        let report = ok(&mut brain, "time_report", json!({"from": day}));
        assert_eq!(report["days"][0]["cards"][0]["card"], "Pipeline");
        assert!(report["days"][0]["recordings"][0]["id"] == "20261127-090000");
        let context = ok(&mut brain, "work_context", json!({"from": day}));
        assert_eq!(context["days"][0]["cards"][0]["card"], "Pipeline");
        assert_eq!(
            context["days"][0]["recordings"][0]["transcript_excerpt"],
            "[00:01] do arquivo"
        );
        assert_eq!(
            context["days"][0]["recordings"][0]["from"],
            started.format("%H:%M").to_string()
        );
        let screens = ok(&mut brain, "recording_screens", json!({"id": "20261127-090000"}));
        assert_eq!(screens["frames"][0]["at"], "01:01");
        assert!(
            screens["frames"][0]["path"]
                .as_str()
                .unwrap()
                .ends_with("frames/a.webp")
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
