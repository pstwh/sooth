use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_lock(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(dir) = current {
        let candidate = dir.join("Cargo.lock");
        if candidate.is_file() {
            return Some(candidate);
        }
        current = dir.parent();
    }
    None
}

struct Package {
    version: String,
    dependencies: Vec<String>,
}

fn parse_lock(content: &str) -> Vec<(String, Package)> {
    let mut packages = Vec::new();
    for block in content.split("[[package]]").skip(1) {
        let mut name = String::new();
        let mut version = String::new();
        let mut dependencies = Vec::new();
        let mut in_dependencies = false;
        for line in block.lines() {
            let line = line.trim();
            if in_dependencies {
                if line.starts_with(']') {
                    in_dependencies = false;
                } else {
                    dependencies.push(line.trim_matches(|c| c == '"' || c == ',').to_string());
                }
                continue;
            }
            if let Some(value) = line.strip_prefix("name = ") {
                name = value.trim_matches('"').to_string();
            } else if let Some(value) = line.strip_prefix("version = ") {
                version = value.trim_matches('"').to_string();
            } else if line.starts_with("dependencies = [") {
                in_dependencies = !line.ends_with(']');
            }
        }
        packages.push((name, Package { version, dependencies }));
    }
    packages
}

fn egui_closure(content: &str) -> String {
    let packages = parse_lock(content);
    let mut by_name: HashMap<&str, Vec<&Package>> = HashMap::new();
    for (name, package) in &packages {
        by_name.entry(name.as_str()).or_default().push(package);
    }
    let mut seen = BTreeSet::new();
    let mut stack = vec!["egui".to_string()];
    while let Some(spec) = stack.pop() {
        let mut parts = spec.split_whitespace();
        let name = parts.next().unwrap_or_default();
        let version = parts.next();
        let Some(candidates) = by_name.get(name) else {
            continue;
        };
        let Some(package) = candidates
            .iter()
            .find(|p| version.is_none_or(|v| p.version == v))
            .or(candidates.first())
        else {
            continue;
        };
        if seen.insert(format!("{name} {}", package.version)) {
            stack.extend(package.dependencies.iter().cloned());
        }
    }
    const LAYOUT_CRATES: [&str; 10] = [
        "egui",
        "epaint",
        "emath",
        "ecolor",
        "epaint_default_fonts",
        "ahash",
        "nohash-hasher",
        "accesskit",
        "smallvec",
        "parking_lot",
    ];
    seen.into_iter()
        .filter(|entry| LAYOUT_CRATES.contains(&entry.split_whitespace().next().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join(";")
}

fn main() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let rustc_version = Command::new(rustc)
        .arg("-vV")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
        .unwrap_or_default();
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let lock = find_lock(&manifest_dir);
    if let Some(lock) = &lock {
        println!("cargo:rerun-if-changed={}", lock.display());
    }
    let closure = lock
        .and_then(|lock| std::fs::read_to_string(lock).ok())
        .map(|content| egui_closure(&content))
        .unwrap_or_default();
    let debug = std::env::var("CARGO_CFG_DEBUG_ASSERTIONS").is_ok();
    let target = std::env::var("TARGET").unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    rustc_version.hash(&mut hasher);
    closure.hash(&mut hasher);
    debug.hash(&mut hasher);
    target.hash(&mut hasher);
    println!("cargo:rustc-env=SOOTH_ABI_SEED={}", hasher.finish());
    println!("cargo:rustc-env=SOOTH_EGUI_CLOSURE={closure}");
    println!("cargo:rerun-if-changed=build.rs");
}
