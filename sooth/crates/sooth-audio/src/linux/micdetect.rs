use std::collections::HashSet;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct Stream {
    pub index: String,
    pub pid: String,
    pub app: String,
    pub media: String,
    source: String,
    corked: bool,
}

pub struct MicProbe {
    self_pid: String,
}

impl Default for MicProbe {
    fn default() -> Self {
        Self::new()
    }
}

fn quoted(line: &str) -> String {
    line.split('"').nth(1).unwrap_or_default().to_string()
}

fn parse_source_outputs(text: &str) -> Vec<Stream> {
    text.split("Source Output #")
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(|block| {
            let mut stream = Stream {
                index: block.split_whitespace().next().unwrap_or_default().to_string(),
                ..Stream::default()
            };
            for line in block.lines().map(str::trim) {
                if let Some(rest) = line.strip_prefix("Source:") {
                    stream.source = rest.trim().to_string();
                } else if let Some(rest) = line.strip_prefix("Corked:") {
                    stream.corked = rest.contains("yes");
                } else if line.starts_with("application.process.id") {
                    stream.pid = quoted(line);
                } else if line.starts_with("application.name") {
                    stream.app = quoted(line);
                } else if line.starts_with("media.name") {
                    stream.media = quoted(line);
                }
            }
            stream
        })
        .collect()
}

fn monitor_source_indexes() -> std::io::Result<HashSet<String>> {
    let output = Command::new("pactl").args(["list", "short", "sources"]).output()?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let index = fields.next()?;
            let name = fields.next()?;
            name.ends_with(".monitor").then(|| index.to_string())
        })
        .collect())
}

impl MicProbe {
    pub fn new() -> Self {
        Self {
            self_pid: std::process::id().to_string(),
        }
    }

    fn is_self(&self, stream: &Stream) -> bool {
        if !stream.pid.is_empty() {
            return stream.pid == self.self_pid;
        }
        stream.app == "sooth"
    }

    pub fn external_streams(&self) -> std::io::Result<Vec<Stream>> {
        let monitors = monitor_source_indexes()?;
        let output = Command::new("pactl").args(["list", "source-outputs"]).output()?;
        if !output.status.success() {
            return Err(std::io::Error::other("pactl list source-outputs failed"));
        }
        Ok(parse_source_outputs(&String::from_utf8_lossy(&output.stdout))
            .into_iter()
            .filter(|s| !s.corked && !s.source.is_empty() && !monitors.contains(&s.source) && !self.is_self(s))
            .collect())
    }

    pub fn mic_busy(&self) -> std::io::Result<bool> {
        Ok(!self.external_streams()?.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks() {
        let text = "Source Output #12\n\tDriver: protocol-native.c\n\tSource: 3\n\tCorked: no\n\tProperties:\n\t\tapplication.name = \"Firefox\"\n\t\tapplication.process.id = \"999\"\n\t\tmedia.name = \"AudioCallbackDriver\"\nSource Output #13\n\tSource: 4\n\tCorked: yes\n";
        let streams = parse_source_outputs(text);
        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].index, "12");
        assert_eq!(streams[0].source, "3");
        assert_eq!(streams[0].pid, "999");
        assert_eq!(streams[0].app, "Firefox");
        assert!(!streams[0].corked);
        assert!(streams[1].corked);
    }
}
