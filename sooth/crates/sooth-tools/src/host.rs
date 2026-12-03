use std::ffi::{CStr, CString, c_char};
use std::path::{Path, PathBuf};

use libloading::Library;
use serde_json::{Value, json};

use crate::{CALL_SYMBOL, DESCRIBE_SYMBOL, FREE_SYMBOL, TOOLS_VERSION, VERSION_SYMBOL};

type VersionFn = extern "C" fn() -> u32;
type DescribeFn = extern "C" fn() -> *mut c_char;
type CallFn = unsafe extern "C" fn(*const c_char) -> *mut c_char;
type FreeFn = unsafe extern "C" fn(*mut c_char);

pub struct PluginTools {
    pub id: String,
    pub instructions: String,
    pub tools: Vec<Value>,
    pub path: PathBuf,
    call: CallFn,
    free: FreeFn,
    _library: Library,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn data_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(appdata).join("sooth");
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("share"))
        .join("sooth")
}

pub fn default_plugin_dir() -> PathBuf {
    data_dir().join("plugins")
}

pub fn installed_dir() -> PathBuf {
    default_plugin_dir().join("installed")
}

pub fn search_dirs(user_dirs: &[String]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(env) = std::env::var_os("SOOTH_PLUGINS") {
        dirs.extend(std::env::split_paths(&env));
    }
    dirs.extend(user_dirs.iter().filter(|d| !d.trim().is_empty()).map(PathBuf::from));
    dirs.push(installed_dir());
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(exe_dir.join("plugins"));
        if let Some(prefix) = exe_dir.parent() {
            dirs.push(prefix.join("share").join("sooth").join("plugins"));
        }
        dirs.push(exe_dir);
    }
    dirs.push(default_plugin_dir());
    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

pub fn is_plugin_library(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let extension_ok = matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("so") | Some("dll") | Some("dylib")
    );
    extension_ok && (name.starts_with("libsooth_") || name.starts_with("sooth_"))
}

fn take_string(raw: *mut c_char, free: FreeFn) -> String {
    if raw.is_null() {
        return String::new();
    }
    let text = unsafe { CStr::from_ptr(raw) }.to_string_lossy().to_string();
    unsafe { free(raw) };
    text
}

impl PluginTools {
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        let library = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
        let symbols = unsafe {
            (
                library.get::<VersionFn>(VERSION_SYMBOL).map(|s| *s),
                library.get::<DescribeFn>(DESCRIBE_SYMBOL).map(|s| *s),
                library.get::<CallFn>(CALL_SYMBOL).map(|s| *s),
                library.get::<FreeFn>(FREE_SYMBOL).map(|s| *s),
            )
        };
        let (Ok(version), Ok(describe), Ok(call), Ok(free)) = symbols else {
            return Ok(None);
        };
        let found = version();
        if found != TOOLS_VERSION {
            return Err(format!(
                "plugin tools are version {found}, sooth uses {TOOLS_VERSION}: reinstall the plugin"
            ));
        }
        let described: Value =
            serde_json::from_str(&take_string(describe(), free)).map_err(|e| format!("invalid description: {e}"))?;
        if let Some(error) = described.get("error").and_then(Value::as_str) {
            return Err(error.to_string());
        }
        let text = |key: &str| {
            described
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        Ok(Some(Self {
            id: text("id"),
            instructions: text("instructions"),
            tools: described
                .get("tools")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            path: path.to_path_buf(),
            call,
            free,
            _library: library,
        }))
    }

    fn request(&self, request: &Value) -> Result<Value, String> {
        let request = CString::new(request.to_string()).map_err(|e| e.to_string())?;
        let raw = unsafe { (self.call)(request.as_ptr()) };
        let reply: Value = serde_json::from_str(&take_string(raw, self.free)).map_err(|e| e.to_string())?;
        if let Some(error) = reply.get("error") {
            return Err(error.as_str().map(str::to_string).unwrap_or_else(|| error.to_string()));
        }
        Ok(reply.get("ok").cloned().unwrap_or(Value::Null))
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.tools
            .iter()
            .any(|t| t.get("name").and_then(Value::as_str) == Some(name))
    }

    pub fn call(&self, name: &str, arguments: &Value, vault_root: &Path) -> Result<Value, String> {
        self.request(&json!({
            "op": "call",
            "name": name,
            "arguments": arguments,
            "vault": vault_root.to_string_lossy(),
        }))
    }

    pub fn work_context(&self, first: &str, last: &str, vault_root: &Path) -> Option<Value> {
        self.request(&json!({
            "op": "work_context",
            "from": first,
            "to": last,
            "vault": vault_root.to_string_lossy(),
        }))
        .ok()
        .filter(|v| !v.is_null())
    }
}

#[derive(Default)]
pub struct Discovery {
    pub plugins: Vec<PluginTools>,
    pub errors: Vec<(PathBuf, String)>,
}

pub fn discover(dirs: &[PathBuf], disabled: &[String]) -> Discovery {
    let mut found = Discovery::default();
    let mut seen = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_plugin_library(p))
            .collect();
        paths.sort();
        for path in paths {
            let canonical = path.canonicalize().unwrap_or(path);
            if seen.contains(&canonical) {
                continue;
            }
            seen.push(canonical.clone());
            match PluginTools::load(&canonical) {
                Ok(Some(tools)) => {
                    if disabled.contains(&tools.id) || found.plugins.iter().any(|p| p.id == tools.id) {
                        continue;
                    }
                    found.plugins.push(tools);
                }
                Ok(None) => {}
                Err(err) => found.errors.push((canonical, err)),
            }
        }
    }
    found
}
