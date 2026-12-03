use std::path::Path;

use crate::{Catalog, Language, placeholders};

pub fn used_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for call in ["t(\"", "tf(\"", "tn(\""] {
        let mut rest = source;
        while let Some(found) = rest.find(call) {
            let before = rest[..found].chars().next_back();
            let after = &rest[found + call.len()..];
            rest = after;
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            if let Some(end) = after.find('"') {
                let key = &after[..end];
                if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
                    let key = if call == "tn(\"" {
                        format!("{key}.other")
                    } else {
                        key.to_string()
                    };
                    keys.push(key);
                }
            }
        }
    }
    keys
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            out.push((path.display().to_string(), text));
        }
    }
}

pub fn problems(catalog: &Catalog, src: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut files = Vec::new();
    sources(Path::new(src), &mut files);
    for (path, text) in &files {
        for key in used_keys(text) {
            for language in Language::ALL {
                if catalog.lookup(language, &key).is_none() {
                    found.push(format!("{path}: \"{key}\" missing in {}", language.code()));
                }
            }
            if let Some(one) = key.strip_suffix(".other").map(|k| format!("{k}.one")) {
                for language in Language::ALL {
                    if catalog.lookup(language, &one).is_none() {
                        found.push(format!("{path}: \"{one}\" missing in {}", language.code()));
                    }
                }
            }
        }
    }
    for language in Language::ALL {
        let other = if language == Language::English {
            Language::Portuguese
        } else {
            Language::English
        };
        for key in catalog.keys(language) {
            match catalog.lookup(other, key) {
                None => found.push(format!(
                    "\"{key}\" exists in {} but not in {}",
                    language.code(),
                    other.code()
                )),
                Some(translated) if language == Language::English => {
                    let own = catalog.lookup(language, key).unwrap_or_default();
                    if placeholders(own) != placeholders(translated) {
                        found.push(format!("\"{key}\" has different placeholders in en and pt"));
                    }
                }
                Some(_) => {}
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_keys_in_calls_only() {
        let source = "let a = t(\"app.title\"); let b = tf(\"app.greet\", &[]); let c = tn(\"notes.count\", 2, &[]); let d = sort(\"x\"); let e = format(\"y\");";
        assert_eq!(used_keys(source), vec!["app.title", "app.greet", "notes.count.other"]);
    }
}
