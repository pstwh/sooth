use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use pulldown_cmark::{CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};
use sooth_vault::Vault;

use crate::services::terminal::which;
use crate::settings;

pub const DEFAULT_STYLE: &str = "padrao";
const BASE_CSS: &str = include_str!("../../assets/pdf-base.css");
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"];

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub id: String,
    pub name: String,
    pub origin: String,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageSetup {
    pub size: String,
    pub landscape: bool,
    pub title: bool,
    pub format_code: bool,
}

pub fn styles_dir() -> PathBuf {
    settings::config_dir().join("styles")
}

fn title_case(stem: &str) -> String {
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn css_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("css")))
        .collect();
    files.sort();
    files
}

pub fn list_styles(vault_root: Option<&Path>) -> Vec<Style> {
    let mut styles = vec![Style {
        id: DEFAULT_STYLE.into(),
        name: "Padrão".into(),
        origin: "embutido".into(),
        path: None,
    }];
    let mut sources: Vec<(PathBuf, &str, &str)> = vec![(styles_dir(), "sooth", "global")];
    if let Some(root) = vault_root {
        sources.push((root.join(".sooth").join("styles"), "cofre", "cofre"));
        sources.push((
            root.join(".obsidian").join("snippets"),
            "snippet",
            "snippet do Obsidian",
        ));
    }
    for (dir, prefix, origin) in sources {
        for file in css_files(&dir) {
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            styles.push(Style {
                id: format!("{prefix}:{stem}"),
                name: title_case(&stem.replace(['-', '_'], " ")),
                origin: origin.into(),
                path: Some(file),
            });
        }
    }
    styles
}

pub fn browser() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("SOOTH_PDF_BROWSER") {
        return Some(PathBuf::from(custom));
    }
    [
        "google-chrome-stable",
        "google-chrome",
        "chromium",
        "chromium-browser",
        "brave",
        "brave-browser",
        "microsoft-edge",
        "microsoft-edge-stable",
        "vivaldi",
    ]
    .iter()
    .find_map(|name| which(name))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn file_url(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(*byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn strip_frontmatter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return text;
    };
    match rest.find("\n---") {
        Some(end) => {
            let after = &rest[end + 4..];
            after.trim_start_matches(['\r', '\n'])
        }
        None => text,
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("%%") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("%%") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

const CALLOUT_MARK: &str = "\u{27E6}callout:";

fn mark_callouts(text: &str) -> String {
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(open) = &fence {
            if trimmed.starts_with(open.as_str()) {
                fence = None;
            }
            out.push(line.to_string());
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(trimmed[..3].to_string());
            out.push(line.to_string());
            continue;
        }
        let quote_len = line.len() - line.trim_start_matches(['>', ' ']).len();
        let rest = &line[quote_len..];
        if quote_len > 0
            && line[..quote_len].contains('>')
            && let Some(inner) = rest.strip_prefix("[!")
            && let Some(close) = inner.find(']')
        {
            let kind = inner[..close].trim().to_lowercase();
            let title = inner[close + 1..].trim_start_matches(['+', '-']).trim();
            out.push(format!("{}{CALLOUT_MARK}{kind}\u{27E7} {title}", &line[..quote_len]));
            continue;
        }
        out.push(line.to_string());
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn section(text: &str, heading: &str) -> String {
    let wanted = heading.trim().to_lowercase();
    let mut out = Vec::new();
    let mut level = 0usize;
    for line in text.lines() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        let is_heading = hashes > 0 && line.chars().nth(hashes) == Some(' ');
        if level > 0 {
            if is_heading && hashes <= level {
                break;
            }
            out.push(line);
        } else if is_heading && line[hashes..].trim().to_lowercase() == wanted {
            level = hashes;
            out.push(line);
        }
    }
    out.join("\n")
}

fn highlight_and_tags(text: &str) -> String {
    let escaped = escape(text);
    let mut out = String::new();
    let mut parts = escaped.split("==").peekable();
    let mut inside = false;
    let mut first = true;
    while let Some(part) = parts.next() {
        if !first {
            if inside || parts.peek().is_some() {
                out.push_str(if inside { "</mark>" } else { "<mark>" });
                inside = !inside;
            } else {
                out.push_str("==");
            }
        }
        first = false;
        out.push_str(&tags(part));
    }
    if inside {
        out.push_str("</mark>");
    }
    out
}

fn tags(text: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || chars[i - 1].is_whitespace() || chars[i - 1] == '(';
        if chars[i] == '#' && boundary && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_alphanumeric() || matches!(chars[j], '_' | '-' | '/')) {
                j += 1;
            }
            let tag: String = chars[i..j].iter().collect();
            if tag[1..].chars().any(|c| !c.is_ascii_digit()) {
                out.push_str(&format!("<a class=\"tag\">{tag}</a>"));
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub struct Renderer<'a> {
    pub vault: &'a Vault,
    pub depth: usize,
    pub uses_mermaid: bool,
    pub uses_math: bool,
    pub format_code: bool,
}

impl Renderer<'_> {
    fn embed(&mut self, target: &str, label: &str, from: &str) -> String {
        let (name, subpath) = match target.split_once('#') {
            Some((n, s)) => (n, Some(s)),
            None => (target, None),
        };
        let resolved = if name.is_empty() {
            Some(from.to_string())
        } else {
            self.vault.resolve(name, from)
        };
        let Some(path) = resolved else {
            return format!("<span class=\"internal-embed is-unresolved\">{}</span>", escape(target));
        };
        let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
        if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            let width = label
                .split('|')
                .next_back()
                .and_then(|w| w.split('x').next())
                .and_then(|w| w.trim().parse::<u32>().ok());
            let size = width.map(|w| format!(" width=\"{w}\"")).unwrap_or_default();
            return format!(
                "<img class=\"internal-embed image-embed\" src=\"{}\" alt=\"{}\"{size}>",
                file_url(&self.vault.abs(&path)),
                escape(sooth_vault::stem_of(&path))
            );
        }
        if path.ends_with(".md") && !path.ends_with(".excalidraw.md") && self.depth < 3 {
            let Ok(text) = self.vault.read_text(&path) else {
                return String::new();
            };
            let body = strip_frontmatter(&text);
            let body = match subpath {
                Some(heading) if !heading.starts_with('^') => section(body, heading),
                _ => body.to_string(),
            };
            let mut nested = Renderer {
                vault: self.vault,
                depth: self.depth + 1,
                uses_mermaid: false,
                uses_math: false,
                format_code: self.format_code,
            };
            let inner = nested.render(&body, &path);
            self.uses_mermaid |= nested.uses_mermaid;
            self.uses_math |= nested.uses_math;
            return format!(
                "<div class=\"internal-embed markdown-embed\"><div class=\"markdown-embed-content\">{inner}</div></div>"
            );
        }
        format!(
            "<span class=\"internal-embed file-embed\">{}</span>",
            escape(sooth_vault::name_of(&path))
        )
    }

    pub fn render(&mut self, markdown: &str, source: &str) -> String {
        let markdown = mark_callouts(&strip_comments(markdown));
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_MATH
            | Options::ENABLE_WIKILINKS;
        let parser = Parser::new_ext(&markdown, options);
        let mut events: Vec<Event> = Vec::new();
        let mut quotes: Vec<bool> = Vec::new();
        let mut pending_callout = false;
        let mut skip_image = 0usize;
        let mut link_stack: Vec<bool> = Vec::new();
        let mut code_lang: Option<String> = None;
        let mut code_text = String::new();
        let all: Vec<Event> = parser.collect();
        let mut index = 0;
        while index < all.len() {
            let event = all[index].clone();
            index += 1;
            if skip_image > 0 {
                match event {
                    Event::Start(Tag::Image { .. }) => skip_image += 1,
                    Event::End(TagEnd::Image) => skip_image -= 1,
                    _ => {}
                }
                continue;
            }
            if let Some(lang) = &code_lang {
                match event {
                    Event::Text(text) => code_text.push_str(&text),
                    Event::End(TagEnd::CodeBlock) => {
                        let html = if lang == "mermaid" {
                            self.uses_mermaid = true;
                            format!(
                                "<div class=\"block-language-mermaid\"><pre class=\"mermaid\">{}</pre></div>",
                                escape(&code_text)
                            )
                        } else {
                            let class = if lang.is_empty() {
                                String::new()
                            } else {
                                format!(" class=\"language-{lang}\"")
                            };
                            let formatted = if self.format_code {
                                crate::services::format::code(&code_text, lang)
                            } else {
                                None
                            };
                            let source = formatted.as_deref().unwrap_or(&code_text);
                            let body = crate::markdown::code::html(source, lang).unwrap_or_else(|| escape(source));
                            format!("<pre{class}><code{class}>{body}</code></pre>")
                        };
                        events.push(Event::Html(CowStr::from(html)));
                        code_lang = None;
                        code_text.clear();
                    }
                    _ => {}
                }
                continue;
            }
            match event {
                Event::Start(Tag::CodeBlock(kind)) => {
                    code_lang = Some(match kind {
                        CodeBlockKind::Fenced(lang) => {
                            lang.split_whitespace().next().unwrap_or_default().to_lowercase()
                        }
                        CodeBlockKind::Indented => String::new(),
                    });
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    let marker = matches!(all.get(index), Some(Event::Start(Tag::Paragraph)))
                        && matches!(all.get(index + 1), Some(Event::Text(t)) if t.starts_with(CALLOUT_MARK));
                    if marker {
                        let Some(Event::Text(first)) = all.get(index + 1) else {
                            continue;
                        };
                        let body = &first[CALLOUT_MARK.len()..];
                        let close = body.find('\u{27E7}').unwrap_or(body.len());
                        let kind = body[..close].trim().to_string();
                        let rest = body[(close + '\u{27E7}'.len_utf8()).min(body.len())..].trim();
                        let title = if rest.is_empty() {
                            title_case(&kind)
                        } else {
                            rest.to_string()
                        };
                        events.push(Event::Html(CowStr::from(format!(
                            "<div class=\"callout\" data-callout=\"{}\"><div class=\"callout-title\"><div class=\"callout-title-inner\">{}</div></div><div class=\"callout-content\">",
                            escape(&kind),
                            escape(&title)
                        ))));
                        quotes.push(true);
                        index += 2;
                        pending_callout = true;
                    } else {
                        quotes.push(false);
                        events.push(Event::Start(Tag::BlockQuote(None)));
                    }
                }
                Event::End(TagEnd::BlockQuote(kind)) => {
                    if quotes.pop() == Some(true) {
                        events.push(Event::Html(CowStr::from("</div></div>")));
                    } else {
                        events.push(Event::End(TagEnd::BlockQuote(kind)));
                    }
                }
                Event::SoftBreak | Event::HardBreak if pending_callout => {
                    pending_callout = false;
                    events.push(Event::Start(Tag::Paragraph));
                }
                Event::End(TagEnd::Paragraph) if pending_callout => {
                    pending_callout = false;
                }
                Event::Start(Tag::Image {
                    link_type: LinkType::WikiLink { has_pothole },
                    dest_url,
                    ..
                }) => {
                    let mut label = String::new();
                    if has_pothole && let Some(Event::Text(text)) = all.get(index) {
                        label = text.to_string();
                    }
                    let html = self.embed(&dest_url, &label, source);
                    events.push(Event::Html(CowStr::from(html)));
                    skip_image = 1;
                }
                Event::Start(Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    ..
                }) => {
                    link_stack.push(true);
                    events.push(Event::Html(CowStr::from("<span class=\"internal-link\">")));
                }
                Event::Start(Tag::Link { .. }) => {
                    link_stack.push(false);
                    events.push(event);
                }
                Event::End(TagEnd::Link) => {
                    if link_stack.pop() == Some(true) {
                        events.push(Event::Html(CowStr::from("</span>")));
                    } else {
                        events.push(event);
                    }
                }
                Event::Text(text) => {
                    if pending_callout {
                        continue;
                    }
                    events.push(Event::InlineHtml(CowStr::from(highlight_and_tags(&text))));
                }
                Event::InlineMath(math) => {
                    self.uses_math = true;
                    events.push(Event::InlineHtml(CowStr::from(format!(
                        "<span class=\"math math-inline\">\\({}\\)</span>",
                        escape(&math)
                    ))));
                }
                Event::DisplayMath(math) => {
                    self.uses_math = true;
                    events.push(Event::Html(CowStr::from(format!(
                        "<div class=\"math math-block\">\\[{}\\]</div>",
                        escape(&math)
                    ))));
                }
                other => events.push(other),
            }
        }
        let mut out = String::new();
        html::push_html(&mut out, events.into_iter());
        out.replace(
            "<li><input disabled=\"\" type=\"checkbox\"",
            "<li class=\"task-list-item\"><input disabled=\"\" type=\"checkbox\"",
        )
    }
}

fn code_blocks(markdown: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut current: Option<(String, String)> = None;
    for event in Parser::new_ext(markdown, Options::empty()) {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                let lang = lang.split_whitespace().next().unwrap_or_default().to_lowercase();
                current = Some((lang, String::new()));
            }
            Event::Text(text) => {
                if let Some((_, body)) = current.as_mut() {
                    body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => blocks.extend(current.take()),
            _ => {}
        }
    }
    blocks
}

pub fn document(vault: &Vault, path: &str, markdown: &str, style_css: &str, setup: &PageSetup) -> String {
    let mut renderer = Renderer {
        vault,
        depth: 0,
        uses_mermaid: false,
        uses_math: false,
        format_code: setup.format_code,
    };
    if setup.format_code {
        crate::services::format::warm(&code_blocks(strip_frontmatter(markdown)));
    }
    let body = renderer.render(strip_frontmatter(markdown), path);
    let title = sooth_vault::stem_of(path).to_string();
    let starts_with_title = body
        .trim_start()
        .strip_prefix("<h1>")
        .and_then(|rest| rest.split_once("</h1>"))
        .is_some_and(|(heading, _)| heading.trim().eq_ignore_ascii_case(&escape(&title)));
    let inline_title = if setup.title && !starts_with_title {
        format!("<h1 class=\"inline-title\">{}</h1>", escape(&title))
    } else {
        String::new()
    };
    let page = format!(
        "@page {{ size: {} {}; }}",
        if setup.size.is_empty() {
            "A4"
        } else {
            setup.size.as_str()
        },
        if setup.landscape { "landscape" } else { "portrait" }
    );
    let mut scripts = String::new();
    if renderer.uses_mermaid {
        scripts.push_str(
            "<script src=\"https://cdn.jsdelivr.net/npm/mermaid@11.4.1/dist/mermaid.min.js\"></script>\
<script>mermaid.initialize({ startOnLoad: true, theme: 'neutral' });</script>",
        );
    }
    if renderer.uses_math {
        scripts.push_str(
            "<link rel=\"stylesheet\" href=\"https://cdn.jsdelivr.net/npm/katex@0.16.11/dist/katex.min.css\">\
<script src=\"https://cdn.jsdelivr.net/npm/katex@0.16.11/dist/katex.min.js\"></script>\
<script src=\"https://cdn.jsdelivr.net/npm/katex@0.16.11/dist/contrib/auto-render.min.js\"></script>\
<script>document.addEventListener('DOMContentLoaded', () => renderMathInElement(document.body));</script>",
        );
    }
    format!(
        "<!doctype html>\n<html lang=\"pt-BR\"><head><meta charset=\"utf-8\"><title>{}</title>\
<style>{BASE_CSS}</style><style>{page}</style><style>{style_css}</style>{scripts}</head>\
<body class=\"theme-light\"><div class=\"markdown-preview-view markdown-rendered\"><div class=\"markdown-preview-sizer\">\
{inline_title}{body}</div></div></body></html>\n",
        escape(&title)
    )
}

pub fn style_css(style: &Style) -> String {
    style
        .path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

pub fn print(html: &str, output: &Path) -> Result<(), String> {
    let browser = browser().ok_or(
        "nenhum navegador compatível encontrado (Chrome, Chromium, Brave, Edge ou Vivaldi); defina SOOTH_PDF_BROWSER",
    )?;
    let work = std::env::temp_dir().join(format!(
        "sooth-pdf-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let page = work.join("documento.html");
    std::fs::write(&page, html).map_err(|e| e.to_string())?;
    if let Some(parent) = output.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(output);
    let mut child = Command::new(browser)
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .arg("--allow-file-access-from-files")
        .arg("--no-pdf-header-footer")
        .arg("--run-all-compositor-stages-before-draw")
        .arg("--virtual-time-budget=12000")
        .arg(format!("--user-data-dir={}", work.join("profile").display()))
        .arg(format!("--print-to-pdf={}", output.display()))
        .arg(file_url(&page))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("não foi possível abrir o navegador: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = std::fs::remove_dir_all(&work);
            return Err("o navegador demorou demais para gerar o PDF".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let _ = std::fs::remove_dir_all(&work);
    let ok = std::fs::metadata(output).is_ok_and(|m| m.len() > 0);
    if !status.success() || !ok {
        return Err("o navegador não gerou o PDF".into());
    }
    Ok(())
}

pub fn new_style_template(name: &str) -> String {
    format!(
        ".markdown-preview-view,\n.markdown-rendered {{\n  --style-name: \"{name}\";\n  --text: #1f2328;\n  --accent: #1784c7;\n  --table-header-background: #1f2328;\n  --table-header-color: #ffffff;\n  font-family: 'Inter', sans-serif;\n  color: var(--text);\n}}\n\n.markdown-preview-view h1,\n.markdown-preview-view h2,\n.markdown-preview-view h3 {{\n  color: var(--accent);\n}}\n\n@media print {{\n  @page {{\n    margin: 18mm 16mm;\n    @bottom-right {{\n      content: counter(page) \" / \" counter(pages);\n      font-size: 9pt;\n      color: #6e7781;\n    }}\n  }}\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (PathBuf, Vault) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("sooth-pdf-test-{}-{unique}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("img")).unwrap();
        std::fs::write(root.join("img").join("foto.png"), b"png").unwrap();
        std::fs::write(
            root.join("Outra.md"),
            "# Outra\n\nTexto **incluído**.\n\n## Parte\n\nsó a parte\n",
        )
        .unwrap();
        std::fs::write(root.join("Nota.md"), "x").unwrap();
        let vault = Vault::open(root.clone());
        (root, vault)
    }

    #[test]
    fn renders_obsidian_syntax() {
        let (root, vault) = vault();
        let markdown = "---\ntags: [a]\n---\n# Título\n\nUm ==destaque== com #tag e [[Outra|link]].\n\n> [!warning] Cuidado\n> texto do callout\n\n> citação normal\n\n![[foto.png|200]]\n\n![[Outra#Parte]]\n\n%% oculto %%\n\n```mermaid\ngraph TD; A-->B\n```\n\n```json\n{\"chave\": \"<valor>\"}\n```\n\n- [x] feito\n\n$x^2$\n";
        let html = document(
            &vault,
            "Nota.md",
            markdown,
            ".x{}",
            &PageSetup {
                size: "A4".into(),
                landscape: false,
                title: true,
                format_code: false,
            },
        );
        assert!(html.contains("<h1 class=\"inline-title\">Nota</h1>"));
        assert!(!html.contains("tags: [a]"));
        assert!(html.contains("<mark>destaque</mark>"));
        assert!(html.contains("<a class=\"tag\">#tag</a>"));
        assert!(html.contains("<span class=\"internal-link\">link</span>"));
        assert!(html.contains("data-callout=\"warning\""));
        assert!(html.contains("callout-title-inner\">Cuidado"));
        assert!(html.contains("texto do callout"));
        assert!(html.contains("<blockquote>"));
        assert!(html.contains("width=\"200\""));
        assert!(html.contains("file://"));
        assert!(html.contains("só a parte"));
        assert!(!html.contains("Texto <strong>incluído</strong>"));
        assert!(!html.contains("oculto"));
        assert!(html.contains("class=\"mermaid\""));
        assert!(html.contains("<code class=\"language-json\"><span style=\"color:#"));
        assert!(html.contains("&lt;valor&gt;"));
        assert!(html.contains("<li class=\"task-list-item\">"));
        assert!(html.contains("mermaid.min.js"));
        assert!(html.contains("katex"));
        assert!(html.contains("markdown-preview-view markdown-rendered"));
        assert!(html.contains("@page { size: A4 portrait; }"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prints_sample_when_requested() {
        let Some(output) = std::env::var_os("SOOTH_PDF_TEST_OUT").map(PathBuf::from) else {
            return;
        };
        let css = std::env::var_os("SOOTH_PDF_TEST_CSS")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let (root, vault) = vault();
        let markdown = "# Proposta técnica\n\nResumo da solução com ==pontos de atenção== e #projeto.\n\n## Escopo\n\n| Etapa | Responsável | Prazo |\n|---|---|---|\n| Descoberta | Time de dados | 2 semanas |\n| MVP | Engenharia | 6 semanas |\n| Piloto | Cliente | 4 semanas |\n\n> [!note] Observação\n> O piloto depende do acesso aos dados de produção.\n\n### Arquitetura\n\n```mermaid\nflowchart LR\n  A[Usuário] --> B(API)\n  B --> C{Agente}\n  C -->|consulta| D[(Base)]\n```\n\n- [x] Kickoff\n- [ ] Revisão de requisitos\n\n```python\ndef soma(a, b):\n    return a + b\n```\n\n```json\n{\"status\": \"failed\", \"retryable\": true, \"attempts\": 3, \"error\": null}\n```\n\nVeja também [[Outra]].\n";
        let html = document(
            &vault,
            "Proposta.md",
            markdown,
            &css,
            &PageSetup {
                size: "A4".into(),
                landscape: false,
                title: false,
                format_code: true,
            },
        );
        print(&html, &output).unwrap();
        assert!(std::fs::metadata(&output).unwrap().len() > 1000);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skips_inline_title_when_note_starts_with_it() {
        let (root, vault) = vault();
        let setup = PageSetup {
            size: "A4".into(),
            landscape: false,
            title: true,
            format_code: false,
        };
        let html = document(&vault, "Projetos/Pendências.md", "# Pendências\n\ntexto\n", "", &setup);
        assert!(!html.contains("class=\"inline-title\""));
        let html = document(&vault, "Projetos/Pendências.md", "# Outra coisa\n\ntexto\n", "", &setup);
        assert!(html.contains("<h1 class=\"inline-title\">Pendências</h1>"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lists_styles_from_all_sources() {
        let root = std::env::temp_dir().join(format!("sooth-style-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".obsidian").join("snippets")).unwrap();
        std::fs::create_dir_all(root.join(".sooth").join("styles")).unwrap();
        std::fs::write(root.join(".obsidian").join("snippets").join("custom.css"), "a{}").unwrap();
        std::fs::write(root.join(".sooth").join("styles").join("relatorio-cliente.css"), "a{}").unwrap();
        let styles = list_styles(Some(&root));
        assert_eq!(styles[0].id, DEFAULT_STYLE);
        assert!(styles.iter().any(|s| s.id == "snippet:custom" && s.name == "Custom"));
        assert!(
            styles
                .iter()
                .any(|s| s.id == "cofre:relatorio-cliente" && s.name == "Relatorio cliente")
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
