use std::io::Write;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::memo::{SharedCache, TextCache, key_of};
use crate::services::terminal::which;

const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_BYTES: usize = 200_000;
const INDENT: &str = "  ";

static FORMATTED: SharedCache<Option<String>> = LazyLock::new(|| Mutex::new(TextCache::new(512)));

struct Tool {
    program: &'static str,
    args: Vec<String>,
}

fn tool(program: &'static str, args: &[&str]) -> Tool {
    Tool {
        program,
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

fn prettier(extension: &str) -> Vec<Tool> {
    vec![tool("prettier", &["--stdin-filepath", &format!("code.{extension}")])]
}

fn clang(extension: &str) -> Vec<Tool> {
    vec![tool("clang-format", &[&format!("--assume-filename=code.{extension}")])]
}

fn tools(lang: &str) -> Vec<Tool> {
    match lang {
        "rust" | "rs" => vec![tool("rustfmt", &["--edition", "2021", "--emit", "stdout", "--quiet"])],
        "python" | "py" | "py3" | "python3" => vec![tool("ruff", &["format", "-"]), tool("black", &["-q", "-"])],
        "go" | "golang" => vec![tool("gofmt", &[])],
        "sh" | "bash" | "shell" | "zsh" | "shellscript" => vec![tool("shfmt", &["-"])],
        "js" | "javascript" | "mjs" | "cjs" => prettier("js"),
        "jsx" => prettier("jsx"),
        "ts" | "typescript" => prettier("ts"),
        "tsx" => prettier("tsx"),
        "css" => prettier("css"),
        "scss" => prettier("scss"),
        "less" => prettier("less"),
        "html" | "vue" => prettier(lang),
        "yaml" | "yml" => prettier("yaml"),
        "graphql" | "gql" => prettier("graphql"),
        "c" | "h" => clang("c"),
        "cpp" | "c++" | "cc" | "hpp" | "cxx" => clang("cpp"),
        "java" => clang("java"),
        "cs" | "csharp" | "c#" => clang("cs"),
        "proto" | "protobuf" => clang("proto"),
        "xml" | "svg" => vec![tool("xmllint", &["--format", "-"])],
        "toml" => vec![tool("taplo", &["fmt", "-"])],
        "sql" => vec![tool("sqlformat", &["--reindent", "-"])],
        "lua" => vec![tool("stylua", &["-"])],
        _ => Vec::new(),
    }
}

fn run(tool: &Tool, code: &str) -> Option<String> {
    let program = which(tool.program)?;
    let mut child = sooth_tools::process::command(program)
        .args(&tool.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = code.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let _ = writer.join();
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

fn json(code: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(code).ok()?;
    let mut out = String::with_capacity(code.len() * 2);
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = code.trim().chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str(INDENT);
        }
    };
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|n| n.is_whitespace()) {
                    chars.next();
                }
                if chars.peek().is_some_and(|n| *n == '}' || *n == ']') {
                    out.push(chars.next().unwrap_or(c));
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

fn format_now(code: &str, lang: &str) -> Option<String> {
    let formatted = match lang {
        "json" => json(code),
        _ => tools(lang).iter().find_map(|tool| run(tool, code)),
    }?;
    let mut formatted = formatted.trim_end().to_string();
    if lang == "xml" && !code.trim_start().starts_with("<?xml") {
        formatted = formatted
            .strip_prefix("<?xml version=\"1.0\"?>")
            .map(|rest| rest.trim_start().to_string())
            .unwrap_or(formatted);
    }
    if code.ends_with('\n') {
        formatted.push('\n');
    }
    (formatted != code).then_some(formatted)
}

pub fn code(code: &str, lang: &str) -> Option<String> {
    let lang = lang.trim().to_lowercase();
    if code.trim().is_empty() || code.len() > MAX_BYTES {
        return None;
    }
    let key = key_of((code, &lang));
    if let Some(cached) = FORMATTED.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        return cached.as_ref().clone();
    }
    let formatted = format_now(code, &lang);
    FORMATTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, Arc::new(formatted.clone()));
    formatted
}

pub fn warm(blocks: &[(String, String)]) {
    std::thread::scope(|scope| {
        for (lang, text) in blocks {
            scope.spawn(move || code(text, lang));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_key_order_and_values() {
        let input = "{\"z\":1,\"a\":[1, 2,{}],\"s\":\"a, b: {c}\",\"e\":[]}\n";
        let output = code(input, "json").expect("formatted");
        assert_eq!(
            output,
            "{\n  \"z\": 1,\n  \"a\": [\n    1,\n    2,\n    {}\n  ],\n  \"s\": \"a, b: {c}\",\n  \"e\": []\n}\n"
        );
        let original: serde_json::Value = serde_json::from_str(input).unwrap();
        let formatted: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(original, formatted);
    }

    #[test]
    fn invalid_or_unknown_code_is_left_alone() {
        assert!(code("{\"a\": }", "json").is_none());
        assert!(code("whatever", "no-such-language").is_none());
        assert!(code("{\n  \"a\": 1\n}\n", "json").is_none());
    }

    #[test]
    fn rust_uses_rustfmt_when_installed() {
        if which("rustfmt").is_none() {
            return;
        }
        let output = code("fn main(){let x=1;}\n", "rust").expect("formatted");
        assert_eq!(output, "fn main() {\n    let x = 1;\n}\n");
        assert!(code("fn main( {\n", "rust").is_none());
    }
}
