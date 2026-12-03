use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

pub mod build;
pub mod check;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Portuguese,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::Portuguese];

    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Portuguese => "pt",
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Portuguese => "Português",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        let code = code.trim().to_ascii_lowercase();
        let base = code.split(['-', '_', '.', '@']).next().unwrap_or_default();
        match base {
            "en" => Some(Language::English),
            "pt" => Some(Language::Portuguese),
            _ => None,
        }
    }

    fn index(self) -> usize {
        match self {
            Language::English => 0,
            Language::Portuguese => 1,
        }
    }

    fn is_singular(self, count: u64) -> bool {
        count == 1
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::Portuguese,
        _ => Language::English,
    }
}

pub fn set_language(language: Language) {
    CURRENT.store(language.index() as u8, Ordering::Relaxed);
}

pub fn set_language_code(code: &str) {
    set_language(Language::from_code(code).unwrap_or(Language::English));
}

pub fn system_language() -> Language {
    system_locales()
        .iter()
        .find_map(|locale| Language::from_code(locale))
        .unwrap_or(Language::English)
}

fn system_locales() -> Vec<String> {
    let mut locales = Vec::new();
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var)
            && !value.is_empty()
            && value != "C"
            && value != "POSIX"
        {
            locales.push(value);
            break;
        }
    }
    #[cfg(feature = "detect")]
    locales.extend(sys_locale::get_locales());
    locales
}

pub fn resolve(setting: &str) -> Language {
    match setting {
        "" | "system" => system_language(),
        code => Language::from_code(code).unwrap_or_else(system_language),
    }
}

pub fn apply(setting: &str) -> Language {
    let language = resolve(setting);
    set_language(language);
    language
}

type Entries = HashMap<String, &'static str>;

pub struct Catalog {
    sources: [&'static str; 2],
    parsed: OnceLock<[Entries; 2]>,
}

impl Catalog {
    pub const fn new(english: &'static str, portuguese: &'static str) -> Self {
        Self {
            sources: [english, portuguese],
            parsed: OnceLock::new(),
        }
    }

    fn entries(&self) -> &[Entries; 2] {
        self.parsed.get_or_init(|| {
            self.sources.map(|source| {
                parse(source)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(key, value)| (key, &*Box::leak(value.into_boxed_str())))
                    .collect()
            })
        })
    }

    pub fn lookup(&self, language: Language, key: &str) -> Option<&'static str> {
        self.entries()[language.index()].get(key).copied()
    }

    pub fn keys(&self, language: Language) -> Vec<&str> {
        self.entries()[language.index()].keys().map(String::as_str).collect()
    }

    pub fn get(&self, key: &'static str) -> &'static str {
        let current = language();
        self.lookup(current, key)
            .or_else(|| Language::ALL.iter().find_map(|other| self.lookup(*other, key)))
            .unwrap_or(key)
    }

    pub fn format(&self, key: &'static str, args: &[(&str, &dyn Display)]) -> String {
        fill(self.get(key), args)
    }

    pub fn plural(&self, key: &'static str, count: u64, args: &[(&str, &dyn Display)]) -> String {
        let current = language();
        let form = if current.is_singular(count) { "one" } else { "other" };
        let full = format!("{key}.{form}");
        let template = self
            .lookup(current, &full)
            .or_else(|| Language::ALL.iter().find_map(|other| self.lookup(*other, &full)))
            .unwrap_or(key);
        let mut all: Vec<(&str, &dyn Display)> = vec![("count", &count)];
        all.extend_from_slice(args);
        fill(template, &all)
    }
}

pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if is_name(&after[..end]) => {
                let name = &after[..end];
                match args.iter().find(|(arg, _)| *arg == name) {
                    Some((_, value)) => out.push_str(&value.to_string()),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn placeholders(template: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if is_name(&after[..end]) => {
                let name = after[..end].to_string();
                if !names.contains(&name) {
                    names.push(name);
                }
                rest = &after[end + 1..];
            }
            _ => rest = after,
        }
    }
    names.sort();
    names
}

pub fn parse(source: &str) -> Result<Vec<(String, String)>, String> {
    let mut entries = Vec::new();
    let mut section = String::new();
    for (number, raw) in source.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("line {}: expected key = \"value\"", number + 1))?;
        let key = key.trim().trim_matches('"');
        let value = unquote(value.trim()).ok_or_else(|| format!("line {}: invalid string", number + 1))?;
        let full = if section.is_empty() {
            key.to_string()
        } else {
            format!("{section}.{key}")
        };
        entries.push((full, value));
    }
    Ok(entries)
}

fn unquote(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            _ => return None,
        }
    }
    Some(out)
}

#[macro_export]
macro_rules! catalog {
    () => {
        static CATALOG: $crate::Catalog = $crate::Catalog::new(
            include_str!(concat!(env!("OUT_DIR"), "/i18n-en.toml")),
            include_str!(concat!(env!("OUT_DIR"), "/i18n-pt.toml")),
        );

        #[allow(dead_code)]
        pub fn t(key: &'static str) -> &'static str {
            CATALOG.get(key)
        }

        #[allow(dead_code)]
        pub fn tf(key: &'static str, args: &[(&str, &dyn ::std::fmt::Display)]) -> String {
            CATALOG.format(key, args)
        }

        #[allow(dead_code)]
        pub fn tn(key: &'static str, count: u64, args: &[(&str, &dyn ::std::fmt::Display)]) -> String {
            CATALOG.plural(key, count, args)
        }

        #[allow(dead_code)]
        pub fn catalog() -> &'static $crate::Catalog {
            &CATALOG
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: &str = "[app]\ntitle = \"Settings\"\ngreet = \"Hello, {name}!\"\n\n[notes]\ncount.one = \"{count} note\"\ncount.other = \"{count} notes\"\nquote = \"Say \\\"hi\\\"\\n\"\n";
    const PT: &str = "[app]\ntitle = \"Ajustes\"\ngreet = \"Olá, {name}!\"\n\n[notes]\ncount.one = \"{count} nota\"\ncount.other = \"{count} notas\"\n";

    #[test]
    fn looks_up_formats_and_pluralizes_per_language() {
        static CATALOG: Catalog = Catalog::new(EN, PT);
        set_language(Language::Portuguese);
        assert_eq!(CATALOG.get("app.title"), "Ajustes");
        assert_eq!(CATALOG.format("app.greet", &[("name", &"Ana")]), "Olá, Ana!");
        assert_eq!(CATALOG.plural("notes.count", 0, &[]), "0 notas");
        assert_eq!(CATALOG.plural("notes.count", 1, &[]), "1 nota");
        assert_eq!(CATALOG.plural("notes.count", 2, &[]), "2 notas");
        assert_eq!(CATALOG.get("notes.quote"), "Say \"hi\"\n");
        set_language(Language::English);
        assert_eq!(CATALOG.get("app.title"), "Settings");
        assert_eq!(CATALOG.plural("notes.count", 0, &[]), "0 notes");
        assert_eq!(CATALOG.plural("notes.count", 1, &[]), "1 note");
        assert_eq!(CATALOG.get("missing.key"), "missing.key");
    }

    #[test]
    fn fill_keeps_unknown_and_non_placeholder_braces() {
        assert_eq!(fill("{a} {b} {x y} {", &[("a", &1)]), "1 {b} {x y} {");
        assert_eq!(placeholders("{b} {a} {b} {x y}"), vec!["a", "b"]);
    }

    #[test]
    fn languages_come_from_locale_codes() {
        assert_eq!(Language::from_code("pt_BR.UTF-8"), Some(Language::Portuguese));
        assert_eq!(Language::from_code("en-US"), Some(Language::English));
        assert_eq!(Language::from_code("de_DE"), None);
        assert_eq!(resolve("pt"), Language::Portuguese);
        assert_eq!(resolve("en"), Language::English);
    }
}
