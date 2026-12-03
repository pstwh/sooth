mod drawing;
mod extensions;
mod i18n;
mod tools;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mcp_server::{Handler, ServerInfo, ToolResult};
use serde_json::Value;

use crate::extensions::Extensions;
use crate::tools::{Brain, SharedBrain};

const DEFAULT_HTTP_ADDR: &str = "127.0.0.1:8976";

fn app_language() -> String {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let config = match std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        Some(appdata) => PathBuf::from(appdata),
        None => std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config")),
    };
    std::fs::read_to_string(config.join("sooth").join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get("language").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

const INSTRUCTIONS: &str = "sooth is the user's second brain: a Markdown vault compatible with Obsidian. \
Notes link to each other with [[wikilinks]] (also [[Note#Heading]], [[Note|alias]], embeds ![[file]]), carry #tags \
and YAML frontmatter properties, and there is one daily note per day. Callouts look like '> [!note] Title'. \
Meetings are recorded as audio embedded in notes (![[Recording 20261126143000.ogg]]) and their transcripts live right \
below the embed in a '> [!transcript]- Transcrição' callout. \
Guidance: search the vault (search_notes, read_note, related_notes) before answering about the user's projects, \
people, ideas or past meetings instead of relying on memory. Read a note fully before editing it. Prefer append_to_note, \
remember and set_properties over rewriting whole notes, and use edit_note with exact text for targeted changes. \
When creating notes, connect them to existing ones with [[wikilinks]] (check names with search_notes or read_note first) \
and reuse the user's existing tags. Write content in the language of the user's existing notes. Never delete or \
overwrite content unless the user explicitly asks. Paths are relative to the vault root; notes can also be referred \
to by name or alias, like a wikilink.";

impl Handler for Brain {
    fn info(&self) -> ServerInfo {
        ServerInfo {
            name: "sooth",
            title: "sooth",
            version: env!("CARGO_PKG_VERSION"),
            instructions: format!("{INSTRUCTIONS}{}", self.extra_instructions()),
        }
    }

    fn tools(&self) -> Vec<Value> {
        self.tool_list()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult {
        self.call_tool(name, arguments)
    }
}

fn usage() -> ! {
    eprintln!(
        "sooth-mcp: MCP server for the sooth vault (your second brain)\n\n\
         usage:\n\
         \x20 sooth-mcp                   speak MCP over stdio (default)\n\
         \x20 sooth-mcp --http [addr]     streamable HTTP on addr (default {DEFAULT_HTTP_ADDR}), endpoint /mcp\n\
         \x20 sooth-mcp --vault <path>    use this vault (default: SOOTH_VAULT or the last vault opened in sooth)"
    );
    std::process::exit(2)
}

fn config_file() -> Option<PathBuf> {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA")
    {
        return Some(PathBuf::from(appdata).join("sooth").join("config.json"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    let current = base.join("sooth").join("config.json");
    if current.exists() {
        return Some(current);
    }
    Some(base.join("truth").join("config.json"))
}

fn config() -> Value {
    config_file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn default_vault(config: &Value) -> Option<PathBuf> {
    if let Some(env) = std::env::var_os("SOOTH_VAULT").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env));
    }
    let last = config.get("last_vault")?.as_str()?;
    Some(PathBuf::from(last))
}

fn vault_root(vault: &Option<PathBuf>, config: &Value) -> Result<PathBuf, String> {
    let root = vault
        .clone()
        .or_else(|| default_vault(config))
        .ok_or_else(|| "no vault: use --vault <folder>, SOOTH_VAULT or open a vault in sooth".to_string())?;
    if !root.is_dir() {
        return Err(format!("vault {} does not exist", root.display()));
    }
    Ok(root)
}

fn main() {
    sooth_i18n::apply(&app_language());
    let mut vault = None;
    let mut http = None;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--http" | "-http" => {
                let address = match args.peek() {
                    Some(next) if !next.starts_with('-') => args.next().unwrap_or_default(),
                    _ => DEFAULT_HTTP_ADDR.to_string(),
                };
                http = Some(address);
            }
            "--vault" | "-vault" => vault = Some(PathBuf::from(args.next().unwrap_or_else(|| usage()))),
            _ => usage(),
        }
    }
    let config = config();
    let root = match vault_root(&vault, &config) {
        Ok(root) => root,
        Err(err) => {
            eprintln!("sooth-mcp: {err}");
            std::process::exit(1);
        }
    };
    let extensions = Arc::new(Extensions::load(&config));
    for (path, err) in &extensions.plugin_errors {
        eprintln!("sooth-mcp: plugin {}: {err}", path.display());
    }
    let result = match http {
        Some(address) => {
            let shared = Arc::new(Mutex::new(None::<Brain>));
            mcp_server::serve_http(&address, move || {
                let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
                if guard.is_none() {
                    *guard = Some(Brain::with_extensions(root.clone(), extensions.clone()));
                }
                Ok(SharedBrain(shared.clone()))
            })
        }
        None => {
            let mut handler = Brain::with_extensions(root, extensions);
            mcp_server::serve_stdio(&mut handler);
            Ok(())
        }
    };
    if let Err(err) = result {
        eprintln!("sooth-mcp: {err}");
        std::process::exit(1);
    }
}
