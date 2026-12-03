use std::str::FromStr;
use std::sync::{Arc, LazyLock, Mutex};

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};
use sooth_api::theme::{self, Palette};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, FontStyle, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::memo::{SharedCache, TextCache, key_of};

const MAX_BYTES: usize = 200_000;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static JOBS: SharedCache<LayoutJob> = LazyLock::new(|| Mutex::new(TextCache::new(256)));

pub fn warm_up() {
    std::thread::spawn(|| LazyLock::force(&SYNTAXES));
}

fn alias(lang: &str) -> &str {
    match lang {
        "shell" | "console" | "zsh" | "fish" | "shellscript" => "sh",
        "jsonc" | "json5" => "json",
        "golang" => "go",
        "c++" => "cpp",
        "c#" | "csharp" => "cs",
        "py3" | "python3" => "py",
        "ts" | "typescript" => "ts",
        "tsx" => "tsx",
        "jsx" => "js",
        "yml" => "yaml",
        "docker" => "dockerfile",
        "patch" => "diff",
        "kt" => "kotlin",
        other => other,
    }
}

fn syntax_for(lang: &str) -> Option<&'static SyntaxReference> {
    let lang = lang.trim().to_lowercase();
    if lang.is_empty() || matches!(lang.as_str(), "text" | "txt" | "plain" | "plaintext") {
        return None;
    }
    SYNTAXES.find_syntax_by_token(alias(&lang))
}

fn color(value: Color32) -> Color {
    Color {
        r: value.r(),
        g: value.g(),
        b: value.b(),
        a: value.a(),
    }
}

fn rule(selectors: &str, foreground: Option<Color32>, font_style: FontStyle) -> ThemeItem {
    ThemeItem {
        scope: ScopeSelectors::from_str(selectors).unwrap_or_default(),
        style: StyleModifier {
            foreground: foreground.map(color),
            background: None,
            font_style: Some(font_style),
        },
    }
}

fn palette_theme(palette: &Palette) -> Theme {
    let plain = FontStyle::empty();
    Theme {
        settings: ThemeSettings {
            foreground: Some(color(palette.text)),
            ..Default::default()
        },
        scopes: vec![
            rule("punctuation, keyword.operator", Some(palette.text_secondary), plain),
            rule("keyword, storage, storage.modifier", Some(palette.purple), plain),
            rule(
                "storage.type, support.type, entity.name.type, entity.name.class, support.class, entity.other.inherited-class",
                Some(palette.accent),
                plain,
            ),
            rule(
                "entity.name.function, support.function, meta.function-call variable.function, variable.function",
                Some(palette.blue),
                plain,
            ),
            rule(
                "string, string punctuation.definition.string",
                Some(palette.green),
                plain,
            ),
            rule(
                "constant.numeric, constant.language, constant.character, constant.other, support.constant",
                Some(palette.orange),
                plain,
            ),
            rule("entity.name.tag", Some(palette.red), plain),
            rule("entity.other.attribute-name", Some(palette.orange), plain),
            rule(
                "meta.mapping.key string, support.type.property-name, meta.object-literal.key, entity.name.key",
                Some(palette.red),
                plain,
            ),
            rule("variable.parameter", Some(palette.text), FontStyle::ITALIC),
            rule(
                "markup.heading, markup.heading entity.name",
                Some(palette.blue),
                FontStyle::BOLD,
            ),
            rule("markup.bold", None, FontStyle::BOLD),
            rule("markup.italic", None, FontStyle::ITALIC),
            rule("markup.inserted", Some(palette.green), plain),
            rule("markup.deleted", Some(palette.red), plain),
            rule(
                "markup.changed, meta.diff.range, meta.diff.header",
                Some(palette.purple),
                plain,
            ),
            rule("invalid", Some(palette.red), plain),
            rule(
                "comment, punctuation.definition.comment",
                Some(palette.text_tertiary),
                FontStyle::ITALIC,
            ),
        ],
        ..Default::default()
    }
}

fn build(text: &str, syntax: &SyntaxReference, palette: &Palette, size: f32) -> Option<LayoutJob> {
    let theme = palette_theme(palette);
    let mut highlighter = HighlightLines::new(syntax, &theme);
    let mut job = LayoutJob::default();
    for line in LinesWithEndings::from(text) {
        let spans = highlighter.highlight_line(line, &SYNTAXES).ok()?;
        for (style, piece) in spans {
            let bold = style.font_style.contains(FontStyle::BOLD);
            let font: FontId = if bold {
                theme::mono_medium(size)
            } else {
                theme::mono(size)
            };
            let foreground = style.foreground;
            job.append(
                piece,
                0.0,
                TextFormat {
                    font_id: font,
                    color: Color32::from_rgba_unmultiplied(foreground.r, foreground.g, foreground.b, foreground.a),
                    italics: style.font_style.contains(FontStyle::ITALIC),
                    ..Default::default()
                },
            );
        }
    }
    Some(job)
}

pub fn highlight(text: &str, lang: &str, palette: &Palette, size: f32) -> Option<Arc<LayoutJob>> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let syntax = syntax_for(lang)?;
    let key = key_of((text, &syntax.name, palette.dark, size.to_bits()));
    if let Some(job) = JOBS.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        return Some(job);
    }
    let job = Arc::new(build(text, syntax, palette, size)?);
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).insert(key, job.clone());
    Some(job)
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn html(text: &str, lang: &str) -> Option<String> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let syntax = syntax_for(lang)?;
    let palette = Palette::light();
    let theme = palette_theme(&palette);
    let mut highlighter = HighlightLines::new(syntax, &theme);
    let mut out = String::with_capacity(text.len() * 2);
    for line in LinesWithEndings::from(text) {
        for (style, piece) in highlighter.highlight_line(line, &SYNTAXES).ok()? {
            let Color { r, g, b, .. } = style.foreground;
            let mut css = format!("color:#{r:02x}{g:02x}{b:02x}");
            if style.font_style.contains(FontStyle::BOLD) {
                css.push_str(";font-weight:600");
            }
            if style.font_style.contains(FontStyle::ITALIC) {
                css.push_str(";font-style:italic");
            }
            out.push_str(&format!("<span style=\"{css}\">{}</span>", escape_html(piece)));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(job: &LayoutJob, palette: &Palette) -> Vec<(String, bool)> {
        job.sections
            .iter()
            .map(|section| {
                (
                    job.text[section.byte_range.start.0..section.byte_range.end.0].to_string(),
                    section.format.color != palette.text,
                )
            })
            .collect()
    }

    #[test]
    fn colors_common_languages() {
        let palette = Palette::light();
        for (lang, code) in [
            ("json", "{\"name\": \"sooth\", \"count\": 3, \"ok\": true}\n"),
            ("rust", "fn main() { let x = 1; }\n"),
            ("python", "def soma(a, b):\n    return a + b  # comment\n"),
            ("ts", "const x: number = 1;\n"),
            ("yaml", "key: value\nlist:\n  - 1\n"),
            ("toml", "[package]\nname = \"sooth\"\n"),
            ("bash", "echo \"oi\" | grep o\n"),
            ("sql", "SELECT * FROM notes WHERE id = 1;\n"),
            ("diff", "-old\n+new\n"),
            ("dockerfile", "FROM ubuntu:22.04\nRUN apt-get update\n"),
        ] {
            let job = highlight(code, lang, &palette, 13.0).unwrap_or_else(|| panic!("{lang} not supported"));
            assert_eq!(job.text, code);
            assert!(
                colors(&job, &palette).iter().any(|(_, colored)| *colored),
                "{lang} has no colors"
            );
        }
    }

    #[test]
    fn json_keys_and_values_differ() {
        let palette = Palette::light();
        let job = highlight("{\"name\": \"sooth\"}\n", "json", &palette, 13.0).expect("json");
        let color_of = |needle: &str| {
            job.sections
                .iter()
                .find(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].contains(needle))
                .map(|s| s.format.color)
        };
        assert_ne!(color_of("name"), color_of("sooth"));
    }

    #[test]
    fn html_colors_json_and_escapes() {
        let out = html("{\"a\": \"<b>\"}\n", "json").expect("json");
        assert!(out.contains("<span style=\"color:#"));
        assert!(out.contains("&lt;b&gt;"));
        assert!(!out.contains("<b>"));
        assert!(html("x", "no-such-language").is_none());
    }

    #[test]
    fn unknown_languages_stay_plain() {
        assert!(highlight("x", "", &Palette::light(), 13.0).is_none());
        assert!(highlight("x", "text", &Palette::light(), 13.0).is_none());
        assert!(highlight("x", "no-such-language", &Palette::light(), 13.0).is_none());
    }
}
