use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, InlineTable, Item, Value};

use crate::i18n::{t, tf};
use crate::settings::{cache_dir, data_dir};

pub const SOURCE_REPO: &str = "https://github.com/pstwh/sooth";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RUSTC: &str = env!("SOOTH_RUSTC");
const COMMIT: &str = env!("SOOTH_COMMIT");
const SOURCE_DIR: &str = env!("SOOTH_SOURCE_DIR");
const INSTALLED_MEMBERS: &str = "plugins-installed";
const SOURCE_MANIFEST: &str = ".Cargo.toml.source";
const SKIPPED_DIRS: [&str; 4] = ["target", ".git", "node_modules", INSTALLED_MEMBERS];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installed {
    pub package: String,
    pub source: String,
    pub file: String,
    pub built_for: String,
    #[serde(default)]
    pub revision: Option<String>,
    pub installed_at: String,
}

pub enum Event {
    Log(String),
    Done(Result<Vec<Installed>, String>),
}

struct Package {
    dir: PathBuf,
    name: String,
    lib: String,
}

pub fn installed_dir() -> PathBuf {
    sooth_tools::host::installed_dir()
}

fn registry_path() -> PathBuf {
    installed_dir().join("installed.json")
}

pub fn registry() -> Vec<Installed> {
    std::fs::read_to_string(registry_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_registry(list: &[Installed]) -> Result<(), String> {
    std::fs::create_dir_all(installed_dir()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(registry_path(), text).map_err(|e| e.to_string())
}

pub fn build_id() -> String {
    let commit: String = COMMIT.chars().take(10).collect();
    if commit.is_empty() {
        VERSION.to_string()
    } else {
        format!("{VERSION}+{commit}")
    }
}

pub fn is_stale(entry: &Installed) -> bool {
    entry.built_for != build_id()
}

pub fn remove(package: &str) -> Result<(), String> {
    let mut list = registry();
    let Some(index) = list.iter().position(|e| e.package == package) else {
        return Err(tf("plugins.install.not_installed", &[("package", &package)]));
    };
    let entry = list.remove(index);
    let file = installed_dir().join(&entry.file);
    if file.exists() {
        std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    }
    if let Ok(entries) = std::fs::read_dir(data_dir().join("plugin-sdk")) {
        for sdk in entries.flatten() {
            let _ = std::fs::remove_dir_all(sdk.path().join(INSTALLED_MEMBERS).join(package));
        }
    }
    save_registry(&list)
}

pub fn install(sources: Vec<String>, events: Sender<Event>) {
    let log = |line: String| {
        let _ = events.send(Event::Log(line));
    };
    let result = run(&sources, &log);
    if let Err(err) = &result {
        log(tf("plugins.install.error", &[("error", err)]));
    }
    let _ = events.send(Event::Done(result));
}

fn run(sources: &[String], log: &dyn Fn(String)) -> Result<Vec<Installed>, String> {
    let mut fetched = Vec::new();
    for source in sources {
        let (dir, revision, origin) = fetch(source, log)?;
        let packages = find_packages(&dir);
        if packages.is_empty() {
            return Err(tf("plugins.install.no_plugin", &[("origin", &origin)]));
        }
        log(format!(
            "{}: {}",
            origin,
            packages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
        ));
        fetched.push((packages, revision, origin));
    }
    let sdk = prepare_sdk(log)?;
    for (packages, _, _) in &fetched {
        for package in packages {
            add_member(&sdk, package)?;
        }
    }
    let fresh: std::collections::HashSet<String> = fetched
        .iter()
        .flat_map(|(packages, _, _)| packages.iter().map(|p| p.name.clone()))
        .collect();
    for entry in registry() {
        if fresh.contains(&entry.package) {
            continue;
        }
        if let Some(package) = package_of(&sdk.join(INSTALLED_MEMBERS).join(&entry.package)) {
            fetched.push((vec![package], entry.revision.clone(), entry.source.clone()));
        }
    }
    patch_workspace(&sdk)?;
    let cargo = toolchain(log)?;
    let target = cache_dir().join("plugin-build");
    log(tf("plugins.install.building", &[("rustc", &RUSTC)]));
    let mut command = sooth_tools::process::command(&cargo[0]);
    command
        .args(&cargo[1..])
        .args(["build", "--release", "--workspace"])
        .current_dir(&sdk)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_TERM_COLOR", "never")
        .env_remove("RUSTFLAGS");
    stream(&mut command, log)?;
    let built = target.join("release");
    let dir = installed_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut list = registry();
    let mut done = Vec::new();
    let now = chrono::Local::now().to_rfc3339();
    for (packages, revision, origin) in fetched {
        for package in packages {
            let library = format!(
                "{}{}{}",
                std::env::consts::DLL_PREFIX,
                package.lib,
                std::env::consts::DLL_SUFFIX
            );
            let from = built.join(&library);
            if !from.exists() {
                return Err(tf("plugins.install.missing_library", &[("library", &library)]));
            }
            let stem = if package.lib.starts_with("sooth_") {
                package.lib.clone()
            } else {
                format!("sooth_{}", package.lib)
            };
            let file = format!("{}{stem}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
            let temp = dir.join(format!(".{file}.new"));
            std::fs::copy(&from, &temp).map_err(|e| e.to_string())?;
            std::fs::rename(&temp, dir.join(&file)).map_err(|e| e.to_string())?;
            log(tf("plugins.install.installed", &[("file", &file)]));
            let entry = Installed {
                package: package.name.clone(),
                source: origin.clone(),
                file,
                built_for: build_id(),
                revision: revision.clone(),
                installed_at: now.clone(),
            };
            list.retain(|e| e.package != entry.package);
            list.push(entry.clone());
            done.push(entry);
        }
    }
    save_registry(&list)?;
    Ok(done)
}

fn slug(text: &str) -> String {
    let cleaned: String = text
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() { "plugin".into() } else { cleaned }
}

pub fn normalize_url(source: &str) -> Option<String> {
    let source = source.trim();
    if source.contains("://") || source.starts_with("git@") {
        return Some(source.to_string());
    }
    if let Some(rest) = source.strip_prefix("github.com/") {
        return Some(format!("https://github.com/{rest}"));
    }
    let parts: Vec<&str> = source.split('/').collect();
    let shorthand = parts.len() == 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    shorthand.then(|| format!("https://github.com/{source}"))
}

fn expand_home(source: &str) -> PathBuf {
    match source.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(rest))
            .unwrap_or_else(|| PathBuf::from(source)),
        None => PathBuf::from(source),
    }
}

fn git_revision(dir: &Path) -> Option<String> {
    let output = sooth_tools::process::command("git")
        .args(["-C"])
        .arg(dir)
        .args(["rev-parse", "--short", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn fetch(source: &str, log: &dyn Fn(String)) -> Result<(PathBuf, Option<String>, String), String> {
    let source = source.trim();
    if source.is_empty() {
        return Err(t("plugins.install.empty_source").into());
    }
    let local = expand_home(source);
    if local.is_dir() {
        let dir = local.canonicalize().unwrap_or(local);
        let revision = git_revision(&dir);
        return Ok((dir.clone(), revision, dir.display().to_string()));
    }
    let Some(url) = normalize_url(source) else {
        return Err(tf("plugins.install.bad_source", &[("source", &source)]));
    };
    let dir = data_dir().join("plugins").join("sources").join(slug(&url));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    log(tf("plugins.install.downloading", &[("url", &url)]));
    let mut command = sooth_tools::process::command("git");
    command
        .args(["clone", "--depth", "1", &url])
        .arg(&dir)
        .env("GIT_TERMINAL_PROMPT", "0");
    stream(&mut command, log).map_err(|err| tf("plugins.install.clone_failed", &[("error", &err)]))?;
    let revision = git_revision(&dir);
    Ok((dir, revision, url))
}

fn manifest(path: &Path) -> Option<DocumentMut> {
    std::fs::read_to_string(path).ok()?.parse::<DocumentMut>().ok()
}

fn depends_on_api(doc: &DocumentMut) -> bool {
    let has = |table: Option<&Item>| {
        table
            .and_then(Item::as_table_like)
            .is_some_and(|t| t.contains_key("sooth-api"))
    };
    if has(doc.get("dependencies")) {
        return true;
    }
    doc.get("target")
        .and_then(Item::as_table_like)
        .is_some_and(|targets| targets.iter().any(|(_, target)| has(target.get("dependencies"))))
}

fn package_of(dir: &Path) -> Option<Package> {
    let doc = manifest(&dir.join("Cargo.toml"))?;
    let name = doc.get("package")?.get("name")?.as_str()?.to_string();
    let lib = doc.get("lib");
    let cdylib = lib
        .and_then(|l| l.get("crate-type"))
        .and_then(Item::as_array)
        .is_some_and(|types| types.iter().any(|t| t.as_str() == Some("cdylib")));
    if !cdylib || !depends_on_api(&doc) {
        return None;
    }
    let lib_name = lib
        .and_then(|l| l.get("name"))
        .and_then(Item::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| name.replace('-', "_"));
    Some(Package {
        dir: dir.to_path_buf(),
        name,
        lib: lib_name,
    })
}

fn find_packages(root: &Path) -> Vec<Package> {
    let mut out = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        if let Some(package) = package_of(&dir) {
            out.push(package);
            continue;
        }
        if depth >= 3 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() && !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_str()) {
                pending.push((path, depth + 1));
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn bundled_source() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [
        dir.join("../share/sooth/source.tar.gz"),
        dir.join("../Resources/source.tar.gz"),
        dir.join("source.tar.gz"),
        data_dir().join("source.tar.gz"),
    ]
    .into_iter()
    .find(|p| p.exists())
}

fn extract_tar(archive: &Path, into: &Path) -> Result<(), String> {
    let status = sooth_tools::process::command("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(t("plugins.install.tar_failed").into())
    }
}

fn prepare_sdk(log: &dyn Fn(String)) -> Result<PathBuf, String> {
    let base = data_dir().join("plugin-sdk");
    let repo = PathBuf::from(SOURCE_DIR);
    if bundled_source().is_none() && repo.join(".git").exists() && repo.join("Cargo.lock").exists() {
        let sdk = base.join("dev");
        std::fs::create_dir_all(&sdk).map_err(|e| e.to_string())?;
        log(tf("plugins.install.using_repo", &[("path", &repo.display())]));
        sync_working_tree(&repo, &sdk)?;
        return Ok(sdk);
    }
    let sdk = base.join(build_id());
    if sdk.join("Cargo.lock").exists() {
        return Ok(sdk);
    }
    let temp = base.join(format!(".{}.partial", build_id()));
    if temp.exists() {
        std::fs::remove_dir_all(&temp).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let extracted = if let Some(archive) = bundled_source() {
        log(tf("plugins.install.using_bundled", &[("version", &VERSION)]));
        extract_tar(&archive, &temp)
    } else {
        log(tf("plugins.install.downloading_source", &[("version", &VERSION)]));
        std::fs::remove_dir_all(&temp).map_err(|e| e.to_string())?;
        let mut command = sooth_tools::process::command("git");
        command
            .args(["clone", "--depth", "1", "--branch", &format!("v{VERSION}"), SOURCE_REPO])
            .arg(&temp)
            .env("GIT_TERMINAL_PROMPT", "0");
        stream(&mut command, log)
    };
    if let Err(err) = extracted {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(tf("plugins.install.source_failed", &[("error", &err)]));
    }
    if !temp.join("Cargo.lock").exists() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(t("plugins.install.source_without_lock").into());
    }
    std::fs::copy(temp.join("Cargo.toml"), temp.join(SOURCE_MANIFEST)).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &sdk).map_err(|e| e.to_string())?;
    Ok(sdk)
}

fn sync_working_tree(repo: &Path, sdk: &Path) -> Result<(), String> {
    let output = sooth_tools::process::command("git")
        .args(["-c", "safe.directory=*", "-C"])
        .arg(repo)
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let files: Vec<String> = output
        .stdout
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).to_string())
        .filter(|f| !f.starts_with(".claude/"))
        .collect();
    let wanted: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
    for file in &files {
        let from = repo.join(file);
        if !from.is_file() {
            continue;
        }
        let target = if file == "Cargo.toml" {
            SOURCE_MANIFEST
        } else {
            file.as_str()
        };
        let to = sdk.join(target);
        let bytes = std::fs::read(&from).map_err(|e| e.to_string())?;
        if std::fs::read(&to).is_ok_and(|current| current == bytes) {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&to, &bytes).map_err(|e| e.to_string())?;
    }
    let mut pending = vec![sdk.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(sdk) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if relative == INSTALLED_MEMBERS || relative.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else if relative != "Cargo.toml" && !wanted.contains(relative.as_str()) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text == "target" || text == ".git" {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_tree(&path, &to.join(&name))?;
        } else if file_type.is_file() {
            std::fs::copy(&path, to.join(&name))?;
        }
    }
    Ok(())
}

fn sooth_crates(sdk: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(sdk.join("sooth").join("crates")) else {
        return Vec::new();
    };
    let mut crates: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let name = manifest(&dir.join("Cargo.toml"))?
                .get("package")?
                .get("name")?
                .as_str()?
                .to_string();
            Some((name, dir))
        })
        .collect();
    crates.sort();
    crates
}

fn point_to_local(table: &mut dyn toml_edit::TableLike, crates: &[(String, PathBuf)], member: &Path) {
    let keys: Vec<String> = table.iter().map(|(key, _)| key.to_string()).collect();
    for key in keys {
        let Some(item) = table.get_mut(&key) else {
            continue;
        };
        let package = item
            .get("package")
            .and_then(Item::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| key.clone());
        let Some((_, dir)) = crates.iter().find(|(name, _)| *name == package) else {
            continue;
        };
        if item.get("workspace").and_then(Item::as_bool) == Some(true) {
            continue;
        }
        let relative = relative_path(member, dir);
        let mut entry = InlineTable::new();
        entry.insert("path", Value::from(relative));
        if let Some(existing) = item.as_table_like() {
            for field in ["features", "optional", "default-features", "package"] {
                if let Some(Item::Value(value)) = existing.get(field) {
                    entry.insert(field, value.clone());
                }
            }
        }
        *item = Item::Value(Value::InlineTable(entry));
    }
}

fn relative_path(from: &Path, to: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".into(); from.len() - common];
    parts.extend(to[common..].iter().map(|c| c.as_os_str().to_string_lossy().to_string()));
    parts.join("/")
}

fn manifests_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() && !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_str()) {
                pending.push(path);
            } else if name == "Cargo.toml" {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn localize_manifest(path: &Path, crates: &[(String, PathBuf)]) -> Result<(), String> {
    let mut doc = manifest(path).ok_or_else(|| tf("plugins.install.invalid_manifest", &[("path", &path.display())]))?;
    let member = path.parent().unwrap_or(path).to_path_buf();
    doc.remove("workspace");
    doc.remove("profile");
    doc.remove("patch");
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = doc.get_mut(section).and_then(Item::as_table_like_mut) {
            point_to_local(table, crates, &member);
        }
    }
    if let Some(targets) = doc.get_mut("target").and_then(Item::as_table_like_mut) {
        for (_, target) in targets.iter_mut() {
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(table) = target.get_mut(section).and_then(Item::as_table_like_mut) {
                    point_to_local(table, crates, &member);
                }
            }
        }
    }
    std::fs::write(path, doc.to_string()).map_err(|e| e.to_string())
}

fn add_member(sdk: &Path, package: &Package) -> Result<(), String> {
    let dest = sdk.join(INSTALLED_MEMBERS).join(&package.name);
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
    }
    copy_tree(&package.dir, &dest).map_err(|e| e.to_string())?;
    let crates = sooth_crates(sdk);
    for path in manifests_under(&dest) {
        localize_manifest(&path, &crates)?;
    }
    Ok(())
}

fn patch_workspace(sdk: &Path) -> Result<(), String> {
    let path = sdk.join("Cargo.toml");
    let mut doc = manifest(&sdk.join(SOURCE_MANIFEST)).ok_or(t("plugins.install.invalid_workspace"))?;
    let glob = format!("{INSTALLED_MEMBERS}/*");
    let members = doc
        .get_mut("workspace")
        .and_then(|w| w.get_mut("members"))
        .and_then(Item::as_array_mut)
        .ok_or(t("plugins.install.no_members"))?;
    if !members.iter().any(|m| m.as_str() == Some(glob.as_str())) {
        members.push(glob.as_str());
    }
    let text = doc.to_string();
    if std::fs::read_to_string(&path).is_ok_and(|current| current == text) {
        return Ok(());
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

fn version_of(text: &str) -> Option<String> {
    text.split_whitespace().nth(1).map(str::to_string)
}

fn command_text(program: &str, args: &[&str]) -> Option<String> {
    let output = sooth_tools::process::command(program)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn toolchain(log: &dyn Fn(String)) -> Result<Vec<String>, String> {
    if RUSTC.is_empty() {
        return Ok(vec!["cargo".into()]);
    }
    if command_text("rustc", &["-V"]).as_deref() == Some(RUSTC) {
        return Ok(vec!["cargo".into()]);
    }
    let version = version_of(RUSTC).ok_or(t("plugins.install.unknown_rustc"))?;
    if command_text("rustup", &["--version"]).is_none() {
        return Err(tf("plugins.install.needs_rustup", &[("rustc", &RUSTC)]));
    }
    if command_text("rustup", &["run", &version, "rustc", "-V"]).as_deref() != Some(RUSTC) {
        log(tf("plugins.install.installing_rust", &[("version", &version)]));
        let mut command = sooth_tools::process::command("rustup");
        command.args(["toolchain", "install", &version, "--profile", "minimal"]);
        stream(&mut command, log)?;
    }
    match command_text("rustup", &["run", &version, "rustc", "-V"]) {
        Some(found) if found == RUSTC => Ok(vec!["rustup".into(), "run".into(), version, "cargo".into()]),
        found => Err(tf(
            "plugins.install.rustup_mismatch",
            &[
                ("rustc", &RUSTC),
                ("found", &found.unwrap_or_else(|| t("plugins.install.none").into())),
            ],
        )),
    }
}

fn stream(command: &mut Command, log: &dyn Fn(String)) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut lines = Vec::new();
        if let Some(stdout) = stdout {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                lines.push(line);
            }
        }
        lines
    });
    let mut tail = Vec::new();
    if let Some(stderr) = child.stderr.take() {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let line = line.trim_end().to_string();
            if line.is_empty() {
                continue;
            }
            log(line.clone());
            tail.push(line);
            if tail.len() > 30 {
                tail.remove(0);
            }
        }
    }
    for line in reader.join().unwrap_or_default() {
        if !line.trim().is_empty() {
            log(line);
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(());
    }
    let reason = tail
        .iter()
        .rev()
        .find(|l| l.starts_with("error"))
        .cloned()
        .unwrap_or_else(|| tf("plugins.install.exited", &[("status", &status)]));
    Err(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_sources() {
        assert_eq!(
            normalize_url("pstwh/sooth-plugin").as_deref(),
            Some("https://github.com/pstwh/sooth-plugin")
        );
        assert_eq!(
            normalize_url("github.com/a/b").as_deref(),
            Some("https://github.com/a/b")
        );
        assert_eq!(
            normalize_url("git@github.com:a/b.git").as_deref(),
            Some("git@github.com:a/b.git")
        );
        assert_eq!(normalize_url("not a repo"), None);
        assert_eq!(slug("https://github.com/a/b.git"), "a-b");
        assert_eq!(slug("git@github.com:a/b.git"), "a-b");
    }

    #[test]
    fn rewrites_sooth_dependencies_to_local_paths() {
        let sdk = std::env::temp_dir().join(format!("sooth-sdk-{}", std::process::id()));
        let api = sdk.join("sooth").join("crates").join("sooth-api");
        std::fs::create_dir_all(&api).unwrap();
        std::fs::write(
            api.join("Cargo.toml"),
            "[package]\nname = \"sooth-api\"\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        let source = sdk.join("source");
        std::fs::create_dir_all(source.join("src")).unwrap();
        std::fs::write(
            source.join("Cargo.toml"),
            "[package]\nname = \"sooth-hello\"\nversion = \"0.1.0\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nsooth-api = { git = \"https://github.com/pstwh/sooth\", tag = \"v0.2.0\", features = [\"x\"] }\nserde = \"1\"\n\n[workspace]\n",
        )
        .unwrap();
        let package = package_of(&source).unwrap();
        add_member(&sdk, &package).unwrap();
        let written =
            std::fs::read_to_string(sdk.join(INSTALLED_MEMBERS).join("sooth-hello").join("Cargo.toml")).unwrap();
        assert!(
            written.contains("sooth-api = { path = \"../../sooth/crates/sooth-api\", features = [\"x\"] }"),
            "{written}"
        );
        assert!(written.contains("serde = \"1\""));
        assert!(!written.contains("[workspace]"));
        assert!(!written.contains("git ="));
        std::fs::remove_dir_all(sdk).unwrap();
    }

    #[test]
    fn rewrites_nested_crates_of_a_plugin() {
        let sdk = std::env::temp_dir().join(format!("sooth-sdk-nested-{}", std::process::id()));
        let api = sdk.join("sooth").join("crates").join("sooth-api");
        std::fs::create_dir_all(&api).unwrap();
        std::fs::write(
            api.join("Cargo.toml"),
            "[package]\nname = \"sooth-api\"\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        let source = sdk.join("source");
        let inner = source.join("crates").join("helper");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(
            source.join("Cargo.toml"),
            "[package]\nname = \"sooth-hello\"\nversion = \"0.1.0\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nsooth-api = { git = \"https://github.com/pstwh/sooth\" }\nhelper = { path = \"crates/helper\" }\n\n[workspace]\nmembers = [\"crates/*\"]\n",
        )
        .unwrap();
        std::fs::write(
            inner.join("Cargo.toml"),
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n\n[dependencies]\nsooth-api = { git = \"https://github.com/pstwh/sooth\" }\n",
        )
        .unwrap();
        add_member(&sdk, &package_of(&source).unwrap()).unwrap();
        let member = sdk.join(INSTALLED_MEMBERS).join("sooth-hello");
        let top = std::fs::read_to_string(member.join("Cargo.toml")).unwrap();
        let nested = std::fs::read_to_string(member.join("crates").join("helper").join("Cargo.toml")).unwrap();
        assert!(top.contains("helper = { path = \"crates/helper\" }"), "{top}");
        assert!(!top.contains("[workspace]"));
        assert!(
            nested.contains("sooth-api = { path = \"../../../../sooth/crates/sooth-api\" }"),
            "{nested}"
        );
        std::fs::remove_dir_all(sdk).unwrap();
    }

    #[test]
    fn finds_plugin_packages() {
        let root = std::env::temp_dir().join(format!("sooth-install-{}", std::process::id()));
        let plugin = root.join("crates").join("hello");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(
            plugin.join("Cargo.toml"),
            "[package]\nname = \"sooth-hello\"\nversion = \"0.1.0\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nsooth-api = { git = \"https://github.com/pstwh/sooth\" }\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        std::fs::write(
            root.join("other").join("Cargo.toml"),
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let found = find_packages(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "sooth-hello");
        assert_eq!(found[0].lib, "sooth_hello");
        std::fs::remove_dir_all(root).unwrap();
    }
}
