use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    hide_console(&mut command);
    command
}

pub fn hide_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = home() {
        for extra in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin", ".volta/bin"] {
            dirs.push(home.join(extra));
        }
    }
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            dirs.push(local.join("Volta").join("bin"));
            dirs.push(local.join("Programs").join("nodejs"));
        }
    } else {
        dirs.push("/usr/local/bin".into());
        dirs.push("/opt/homebrew/bin".into());
    }
    dirs
}

fn executable_names(program: &str) -> Vec<String> {
    if !cfg!(windows) {
        return vec![program.to_string()];
    }
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let has_extension = Path::new(program).extension().is_some_and(|ext| {
        let ext = format!(".{}", ext.to_string_lossy()).to_ascii_uppercase();
        extensions.split(';').any(|e| e.eq_ignore_ascii_case(&ext))
    });
    let mut names = Vec::new();
    if has_extension {
        names.push(program.to_string());
    }
    names.extend(
        extensions
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{program}{}", e.to_ascii_lowercase())),
    );
    names
}

pub fn find_program(program: &str) -> Option<PathBuf> {
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        return executable_names(program)
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.is_file());
    }
    let names = executable_names(program);
    search_dirs()
        .into_iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs_on_the_path() {
        assert!(find_program("sh").is_some() || cfg!(windows));
        assert!(find_program("definitely-not-a-real-program-sooth").is_none());
    }

    #[test]
    fn windows_names_include_extensions() {
        let names = executable_names("claude");
        if cfg!(windows) {
            assert!(names.iter().any(|n| n.eq_ignore_ascii_case("claude.exe")));
            assert!(names.iter().any(|n| n.eq_ignore_ascii_case("claude.cmd")));
        } else {
            assert_eq!(names, vec!["claude"]);
        }
    }
}
