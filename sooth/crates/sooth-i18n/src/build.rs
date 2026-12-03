use std::path::{Path, PathBuf};

pub fn bundle() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    bundle_into(&manifest.join("locales"), &out);
}

pub fn bundle_into(locales: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", locales.display());
    for language in ["en", "pt"] {
        let dir = locales.join(language);
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e == "toml"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        let mut text = String::new();
        for file in files {
            println!("cargo:rerun-if-changed={}", file.display());
            let content = std::fs::read_to_string(&file).unwrap_or_default();
            if let Err(error) = crate::parse(&content) {
                panic!("{}: {error}", file.display());
            }
            text.push_str(&content);
            text.push('\n');
        }
        std::fs::write(out.join(format!("i18n-{language}.toml")), text).expect("write catalog");
    }
}
