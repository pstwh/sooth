use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

#[derive(Default)]
pub struct Callbacks {
    pub title: String,
    pub clipboard: Option<String>,
}

impl vt100::Callbacks for Callbacks {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title).trim().to_string();
    }

    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _ty: &[u8], data: &[u8]) {
        use base64::Engine as _;
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
            self.clipboard = Some(String::from_utf8_lossy(&bytes).to_string());
        }
    }
}

pub type Parser = vt100::Parser<Callbacks>;

pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: std::path::PathBuf,
}

pub struct TerminalSession {
    pub parser: Arc<Mutex<Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    exited: Arc<AtomicBool>,
    size: (u16, u16),
    pub exit_code: Option<u32>,
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
}

impl TerminalSession {
    pub fn spawn(spec: &LaunchSpec, rows: u16, cols: u16, colors: Colors, ctx: egui::Context) -> Result<Self, String> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())?;
        let mut command = CommandBuilder::new(&spec.program);
        command.args(&spec.args);
        command.cwd(&spec.cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "sooth");
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        let child = pair.slave.spawn_command(command).map_err(|e| e.to_string())?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().map_err(|e| e.to_string())?));
        let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
            rows,
            cols,
            5000,
            Callbacks::default(),
        )));
        let exited = Arc::new(AtomicBool::new(false));
        {
            let parser = parser.clone();
            let writer = writer.clone();
            let exited = exited.clone();
            std::thread::spawn(move || {
                let mut buffer = vec![0u8; 64 * 1024];
                let mut pending: Vec<u8> = Vec::new();
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            pending.extend_from_slice(&buffer[..n]);
                            let replies = {
                                let Ok(mut parser) = parser.lock() else {
                                    break;
                                };
                                feed(&mut parser, &mut pending, colors)
                            };
                            if !replies.is_empty()
                                && let Ok(mut writer) = writer.lock()
                            {
                                let _ = writer.write_all(&replies);
                                let _ = writer.flush();
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                exited.store(true, Ordering::Release);
                ctx.request_repaint();
            });
        }
        Ok(Self {
            parser,
            writer,
            master: pair.master,
            child,
            exited,
            size: (rows, cols),
            exit_code: None,
        })
    }

    pub fn write(&self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self
            .parser
            .lock()
            .map(|p| p.screen().bracketed_paste())
            .unwrap_or(false);
        let text = text.replace("\r\n", "\n").replace('\n', "\r");
        if bracketed {
            self.write(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.write(text.as_bytes());
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        if (rows, cols) == self.size || rows < 2 || cols < 10 {
            return;
        }
        self.size = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut parser) = self.parser.lock() {
            parser.screen_mut().set_size(rows, cols);
        }
    }

    pub fn alive(&mut self) -> bool {
        if self.exit_code.is_some() {
            return false;
        }
        if let Ok(Some(status)) = self.child.try_wait() {
            self.exit_code = Some(status.exit_code());
            return false;
        }
        if self.exited.load(Ordering::Acquire) {
            self.exit_code = Some(0);
            return false;
        }
        true
    }

    pub fn title(&self) -> String {
        self.parser
            .lock()
            .map(|p| p.callbacks().title.clone())
            .unwrap_or_default()
    }

    pub fn take_clipboard(&self) -> Option<String> {
        self.parser
            .lock()
            .ok()
            .and_then(|mut p| p.callbacks_mut().clipboard.take())
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn hex4(value: u8) -> String {
    format!("{value:02x}{value:02x}")
}

fn color_reply(code: &str, rgb: [u8; 3]) -> Vec<u8> {
    format!(
        "\x1b]{code};rgb:{}/{}/{}\x1b\\",
        hex4(rgb[0]),
        hex4(rgb[1]),
        hex4(rgb[2])
    )
    .into_bytes()
}

#[derive(Clone, Copy)]
enum Query {
    CursorPosition,
    PrimaryAttributes,
    SecondaryAttributes,
    Foreground,
    Background,
    KeyboardFlags,
    Incomplete,
}

fn find_query(bytes: &[u8]) -> Option<(usize, usize, Query)> {
    let patterns: [(&[u8], Query); 9] = [
        (b"\x1b[6n", Query::CursorPosition),
        (b"\x1b[?6n", Query::CursorPosition),
        (b"\x1b[c", Query::PrimaryAttributes),
        (b"\x1b[0c", Query::PrimaryAttributes),
        (b"\x1b[>c", Query::SecondaryAttributes),
        (b"\x1b[>0c", Query::SecondaryAttributes),
        (b"\x1b]10;?", Query::Foreground),
        (b"\x1b]11;?", Query::Background),
        (b"\x1b[?u", Query::KeyboardFlags),
    ];
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != 0x1b {
            index += 1;
            continue;
        }
        let rest = &bytes[index..];
        for (pattern, query) in &patterns {
            if rest.starts_with(pattern) {
                let mut end = index + pattern.len();
                if matches!(query, Query::Foreground | Query::Background) {
                    if bytes.get(end) == Some(&0x07) {
                        end += 1;
                    } else if bytes.get(end) == Some(&0x1b) && bytes.get(end + 1) == Some(&b'\\') {
                        end += 2;
                    }
                }
                return Some((index, end, *query));
            }
        }
        if rest.len() < 7 && patterns.iter().any(|(p, _)| p.starts_with(rest)) {
            return Some((index, bytes.len(), Query::Incomplete));
        }
        index += 1;
    }
    None
}

fn feed(parser: &mut Parser, pending: &mut Vec<u8>, colors: Colors) -> Vec<u8> {
    let mut replies = Vec::new();
    let mut start = 0;
    while let Some((at, end, query)) = find_query(&pending[start..]).map(|(a, e, q)| (a + start, e + start, q)) {
        if matches!(query, Query::Incomplete) {
            parser.process(&pending[start..at]);
            pending.drain(..at);
            return replies;
        }
        parser.process(&pending[start..at]);
        match query {
            Query::CursorPosition => {
                let (row, col) = parser.screen().cursor_position();
                replies.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            Query::PrimaryAttributes => replies.extend_from_slice(b"\x1b[?62;22c"),
            Query::SecondaryAttributes => replies.extend_from_slice(b"\x1b[>1;10;0c"),
            Query::Foreground => replies.extend(color_reply("10", colors.foreground)),
            Query::Background => replies.extend(color_reply("11", colors.background)),
            Query::KeyboardFlags | Query::Incomplete => {}
        }
        start = end;
    }
    parser.process(&pending[start..]);
    pending.clear();
    replies
}

type WhichCache = std::collections::HashMap<String, (std::time::Instant, Option<std::path::PathBuf>)>;

static WHICH: std::sync::LazyLock<std::sync::Mutex<WhichCache>> = std::sync::LazyLock::new(Default::default);

pub fn which(program: &str) -> Option<std::path::PathBuf> {
    if let Some((at, found)) = WHICH.lock().unwrap_or_else(|e| e.into_inner()).get(program)
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return found.clone();
    }
    let found = find_program(program);
    WHICH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(program.to_string(), (std::time::Instant::now(), found.clone()));
    found
}

fn find_program(program: &str) -> Option<std::path::PathBuf> {
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        return candidate.is_file().then(|| candidate.to_path_buf());
    }
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        for extra in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin", ".volta/bin"] {
            dirs.push(home.join(extra));
        }
    }
    dirs.push("/usr/local/bin".into());
    dirs.into_iter()
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors() -> Colors {
        Colors {
            foreground: [0, 0, 0],
            background: [255, 255, 255],
        }
    }

    #[test]
    fn answers_cursor_and_color_queries() {
        let mut parser = vt100::Parser::new_with_callbacks(10, 40, 0, Callbacks::default());
        let mut pending = b"hello\x1b[6n\x1b]11;?\x1b\\\x1b[c".to_vec();
        let replies = feed(&mut parser, &mut pending, colors());
        let text = String::from_utf8(replies).unwrap();
        assert!(text.starts_with("\x1b[1;6R"));
        assert!(text.contains("\x1b]11;rgb:ffff/ffff/ffff\x1b\\"));
        assert!(text.ends_with("\x1b[?62;22c"));
        assert!(pending.is_empty());
        assert_eq!(parser.screen().contents(), "hello");
    }

    #[test]
    fn keeps_split_queries_for_the_next_read() {
        let mut parser = vt100::Parser::new_with_callbacks(10, 40, 0, Callbacks::default());
        let mut pending = b"ab\x1b[".to_vec();
        assert!(feed(&mut parser, &mut pending, colors()).is_empty());
        assert_eq!(pending, b"\x1b[");
        pending.extend_from_slice(b"6n");
        let replies = feed(&mut parser, &mut pending, colors());
        assert_eq!(replies, b"\x1b[1;3R");
    }
}
