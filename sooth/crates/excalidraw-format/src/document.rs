use std::collections::HashMap;

use crate::lzstring;
use crate::scene::Scene;

pub const WARNING_LINE: &str = "==⚠  Switch to EXCALIDRAW VIEW in the MORE OPTIONS menu of this document. ⚠== You can decompress Drawing data with the command palette: 'Decompress current Excalidraw file'. For more info check in plugin settings under 'Saving'";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Markdown,
}

impl Format {
    pub fn for_path(path: &std::path::Path) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if name.ends_with(".excalidraw") {
            Format::Json
        } else {
            Format::Markdown
        }
    }
}

#[derive(Clone, Debug)]
pub struct Document {
    pub format: Format,
    pub header: String,
    pub tail: String,
    pub text_commented_out: bool,
    pub element_links: Vec<(String, String)>,
    pub embedded: Vec<(String, String)>,
    pub scene: Scene,
}

pub fn default_header() -> String {
    format!("---\n\nexcalidraw-plugin: parsed\ntags: [excalidraw]\n\n---\n{WARNING_LINE}\n\n\n")
}

fn is_block_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '!')
}

fn parse_text_elements(section: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut buffer: Vec<&str> = Vec::new();
    for line in section.lines() {
        if buffer.is_empty() && line.trim().is_empty() {
            continue;
        }
        if let Some(position) = line.rfind(" ^").or_else(|| line.starts_with('^').then_some(0)) {
            let id_start = if line[position..].starts_with(" ^") {
                position + 2
            } else {
                position + 1
            };
            let id = line[id_start..].trim_end();
            if is_block_id(id) {
                let text_part = if position == 0 && line.starts_with('^') {
                    ""
                } else {
                    &line[..position]
                };
                buffer.push(text_part);
                let text = buffer.join("\n");
                if id != "_dummy!_" {
                    result.push((id.to_string(), text));
                }
                buffer.clear();
                continue;
            }
        }
        buffer.push(line);
    }
    result
}

fn parse_key_values(section: &str) -> Vec<(String, String)> {
    section
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let (key, value) = line.split_once(": ")?;
            let key = key.trim();
            is_block_id(key).then(|| (key.to_string(), value.trim().to_string()))
        })
        .collect()
}

fn find_line(content: &str, needle: &str) -> Option<usize> {
    let mut offset = 0;
    for line in content.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == needle {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

fn split_sections(data: &str) -> HashMap<String, String> {
    let mut sections = HashMap::new();
    let mut current: Option<String> = None;
    let mut buffer = String::new();
    for line in data.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if let Some(title) = trimmed.strip_prefix("## ") {
            if let Some(name) = current.take() {
                sections.insert(name, std::mem::take(&mut buffer));
            }
            current = Some(title.trim().to_string());
            buffer.clear();
            continue;
        }
        if trimmed == "%%" {
            continue;
        }
        if current.is_some() {
            buffer.push_str(line);
        }
    }
    if let Some(name) = current {
        sections.insert(name, buffer);
    }
    sections
}

fn extract_drawing(after: &str) -> Result<(String, String), String> {
    let fence_start = after.find("```").ok_or("bloco do desenho não encontrado")?;
    let rest = &after[fence_start + 3..];
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let language = rest[..line_end].trim().to_string();
    let body_start = (line_end + 1).min(rest.len());
    let body_and_rest = &rest[body_start..];
    let close = body_and_rest
        .find("\n```")
        .or_else(|| body_and_rest.starts_with("```").then_some(0))
        .ok_or("bloco do desenho sem fechamento")?;
    let body = &body_and_rest[..close];
    let after_close = &body_and_rest[close..];
    let after_close = after_close.trim_start_matches('\n');
    let after_close = after_close.strip_prefix("```").unwrap_or(after_close);
    let after_close = after_close.trim_start_matches(['\n', '\r']);
    let tail = after_close.strip_prefix("%%").unwrap_or(after_close).to_string();
    let json = if language == "compressed-json" {
        lzstring::decompress_from_base64(body).ok_or("não foi possível descomprimir o desenho")?
    } else {
        let end = body.rfind('}').map(|i| i + 1).unwrap_or(body.len());
        body[..end].to_string()
    };
    Ok((json, tail))
}

impl Document {
    pub fn empty(format: Format) -> Self {
        Self {
            format,
            header: default_header(),
            tail: String::new(),
            text_commented_out: false,
            element_links: Vec::new(),
            embedded: Vec::new(),
            scene: Scene::default(),
        }
    }

    pub fn parse(content: &str, format: Format) -> Result<Self, String> {
        match format {
            Format::Json => {
                let scene: Scene = if content.trim().is_empty() {
                    Scene::default()
                } else {
                    serde_json::from_str(content).map_err(|e| format!("JSON inválido: {e}"))?
                };
                Ok(Self {
                    scene,
                    ..Self::empty(Format::Json)
                })
            }
            Format::Markdown => Self::parse_markdown(content),
        }
    }

    fn parse_markdown(content: &str) -> Result<Self, String> {
        let content = content.replace("\r\n", "\n");
        let data_start = find_line(&content, "# Excalidraw Data");
        let drawing_start = find_line(&content, "## Drawing");
        let (header, data) = match data_start {
            Some(start) => (content[..start].to_string(), &content[start..]),
            None => match drawing_start {
                Some(start) => {
                    let header = content[..start].trim_end();
                    let header = header.strip_suffix("%%").unwrap_or(header);
                    (format!("{}\n", header.trim_end()), &content[start..])
                }
                None => (content.clone(), ""),
            },
        };
        let text_commented_out = header.trim_end().ends_with("%%");
        let mut document = Self {
            format: Format::Markdown,
            header,
            tail: String::new(),
            text_commented_out,
            element_links: Vec::new(),
            embedded: Vec::new(),
            scene: Scene::default(),
        };
        if data.is_empty() {
            return Ok(document);
        }
        let drawing_offset = find_line(data, "## Drawing");
        let (sections_part, drawing_part) = match drawing_offset {
            Some(offset) => (&data[..offset], &data[offset + "## Drawing".len()..]),
            None => (data, ""),
        };
        let sections = split_sections(sections_part);
        if !drawing_part.trim().is_empty() {
            let (json, tail) = extract_drawing(drawing_part)?;
            document.scene = serde_json::from_str(&json).map_err(|e| format!("JSON inválido no desenho: {e}"))?;
            document.tail = tail;
        }
        if let Some(section) = sections.get("Element Links") {
            document.element_links = parse_key_values(section);
        }
        if let Some(section) = sections.get("Embedded Files") {
            document.embedded = parse_key_values(section);
        }
        if let Some(section) = sections.get("Text Elements") {
            for (id, text) in parse_text_elements(section) {
                if let Some(element) = document.scene.find_mut(&id)
                    && element.kind == "text"
                    && element.original_text.as_deref().or(element.text.as_deref()) != Some(text.as_str())
                {
                    element.text = Some(text.clone());
                    element.original_text = Some(text);
                }
            }
        }
        Ok(document)
    }

    pub fn embedded_link(&self, file_id: &str) -> Option<String> {
        let raw = &self.embedded.iter().find(|(id, _)| id == file_id)?.1;
        let inner = raw.strip_prefix("[[")?;
        let end = inner.find("]]")?;
        let link = &inner[..end];
        let link = link.split('|').next().unwrap_or(link);
        Some(link.to_string())
    }

    pub fn serialize(&mut self, compress: bool) -> String {
        self.scene.repair_indices();
        match self.format {
            Format::Json => self.scene.to_json(),
            Format::Markdown => self.serialize_markdown(compress),
        }
    }

    fn serialize_markdown(&self, compress: bool) -> String {
        let mut header = self.header.clone();
        if header.trim().is_empty() {
            header = default_header();
        }
        if !header.ends_with('\n') {
            header.push('\n');
        }
        let mut out = header;
        out.push_str("# Excalidraw Data\n\n## Text Elements\n");
        for element in &self.scene.elements {
            if element.kind != "text" || element.is_deleted {
                continue;
            }
            let text = element
                .original_text
                .as_deref()
                .or(element.text.as_deref())
                .unwrap_or("");
            out.push_str(&format!("{text} ^{}\n\n", element.id));
        }
        let alive = |id: &str| self.scene.elements.iter().any(|e| e.id == id && !e.is_deleted);
        let links: Vec<&(String, String)> = self.element_links.iter().filter(|(id, _)| alive(id)).collect();
        if !links.is_empty() {
            out.push_str("## Element Links\n");
            for (id, link) in links {
                out.push_str(&format!("{id}: {link}\n\n"));
            }
        }
        let used: Vec<&(String, String)> = self
            .embedded
            .iter()
            .filter(|(id, value)| {
                value.starts_with("$$")
                    || self
                        .scene
                        .elements
                        .iter()
                        .any(|e| !e.is_deleted && e.file() == Some(id.as_str()))
            })
            .collect();
        if !used.is_empty() {
            out.push_str("## Embedded Files\n");
            for (id, value) in used {
                out.push_str(&format!("{id}: {value}\n\n"));
            }
        }
        if !self.text_commented_out {
            out.push_str("%%\n");
        }
        let json = self.scene.to_json();
        if compress {
            out.push_str(&format!(
                "## Drawing\n```compressed-json\n{}\n```\n%%",
                lzstring::compress_wrapped(&json)
            ));
        } else {
            out.push_str(&format!("## Drawing\n```json\n{json}\n```\n%%"));
        }
        out.push_str(&self.tail);
        out
    }
}

pub fn has_frontmatter_key(content: &str, key: &str) -> bool {
    let Some(rest) = content.strip_prefix("---") else {
        return false;
    };
    let Some(end) = rest.find("\n---") else {
        return false;
    };
    rest[..end]
        .lines()
        .any(|line| line.trim_start().starts_with(&format!("{key}:")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_md() -> Option<std::path::PathBuf> {
        std::env::var_os("SOOTH_EXCALIDRAW_SAMPLE").map(std::path::PathBuf::from)
    }

    fn sample_json() -> Option<std::path::PathBuf> {
        let root = std::path::PathBuf::from(std::env::var_os("SOOTH_EXCALIDRAW_SAMPLE_DIR")?);
        std::fs::read_dir(root)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "excalidraw"))
    }

    #[test]
    fn text_elements_parsing() {
        let section = "\nYOLO\nv8n  ^udhsKCJt\n\nDetect ^pUqoHiyb\n\n^_dummy!_\n\n";
        let parsed = parse_text_elements(section);
        assert_eq!(parsed[0], ("udhsKCJt".to_string(), "YOLO\nv8n ".to_string()));
        assert_eq!(parsed[1], ("pUqoHiyb".to_string(), "Detect".to_string()));
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn markdown_sample_roundtrip() {
        let Some(Ok(content)) = sample_md().map(std::fs::read_to_string) else {
            return;
        };
        let temp = std::env::temp_dir().join(format!("sooth-excalidraw-test-{}.excalidraw.md", std::process::id()));
        std::fs::write(&temp, &content).unwrap();
        let copy = std::fs::read_to_string(&temp).unwrap();
        let mut document = Document::parse(&copy, Format::Markdown).unwrap();
        assert!(!document.scene.elements.is_empty());
        assert!(document.header.contains("excalidraw-plugin: parsed"));
        let count = document.scene.elements.len();
        let plain = document.serialize(false);
        let reparsed = Document::parse(&plain, Format::Markdown).unwrap();
        assert_eq!(reparsed.scene.elements.len(), count);
        assert_eq!(reparsed.header, document.header);
        let compressed = document.serialize(true);
        assert!(compressed.contains("```compressed-json"));
        let again = Document::parse(&compressed, Format::Markdown).unwrap();
        assert_eq!(again.scene.elements.len(), count);
        let texts: Vec<_> = again
            .scene
            .elements
            .iter()
            .filter(|e| e.kind == "text")
            .map(|e| e.original_text.clone())
            .collect();
        let original: Vec<_> = document
            .scene
            .elements
            .iter()
            .filter(|e| e.kind == "text")
            .map(|e| e.original_text.clone())
            .collect();
        assert_eq!(texts, original);
        std::fs::write(&temp, compressed).unwrap();
        std::fs::remove_file(&temp).unwrap();
    }

    #[test]
    fn json_sample_parses() {
        let Some(path) = sample_json() else {
            return;
        };
        let started = std::time::Instant::now();
        let content = std::fs::read_to_string(&path).unwrap();
        let mut document = Document::parse(&content, Format::Json).unwrap();
        assert!(!document.scene.elements.is_empty());
        let out = document.serialize(false);
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let original: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert_eq!(
            value["elements"].as_array().unwrap().len(),
            original["elements"].as_array().unwrap().len()
        );
        assert_eq!(value["files"], original["files"]);
        assert_eq!(value["appState"], original["appState"]);
        assert!(started.elapsed().as_secs() < 20);
        assert_eq!(value["elements"], original["elements"]);
    }

    #[test]
    fn empty_markdown_document() {
        let mut document = Document::empty(Format::Markdown);
        let out = document.serialize(true);
        let parsed = Document::parse(&out, Format::Markdown).unwrap();
        assert!(parsed.scene.elements.is_empty());
        assert!(has_frontmatter_key(&out, "excalidraw-plugin"));
    }
}
