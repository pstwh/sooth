use std::process::Command;

fn pactl(args: &[&str]) -> Option<String> {
    let output = Command::new("pactl").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn source_names() -> Vec<String> {
    pactl(&["list", "short", "sources"])
        .map(|out| {
            out.lines()
                .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn default_microphone() -> Option<String> {
    let sources = source_names();
    let is_mic = |name: &str| !name.ends_with(".monitor");
    if let Some(default) = pactl(&["get-default-source"]).filter(|d| is_mic(d) && sources.contains(d)) {
        return Some(default);
    }
    sources.into_iter().find(|s| is_mic(s))
}

pub fn default_monitor() -> Option<String> {
    let sources = source_names();
    if let Some(sink) = pactl(&["get-default-sink"]).filter(|s| !s.is_empty()) {
        let wanted = format!("{sink}.monitor");
        if sources.contains(&wanted) {
            return Some(wanted);
        }
    }
    sources.into_iter().find(|s| s.ends_with(".monitor"))
}
