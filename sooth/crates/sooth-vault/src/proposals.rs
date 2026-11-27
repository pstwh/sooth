use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub path: String,
    pub kind: String,
    pub summary: String,
    pub created: i64,
    pub base: Option<String>,
    pub content: String,
}

fn data_home() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(appdata);
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn vault_key(root: &Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn directory(root: &Path) -> PathBuf {
    data_home().join("sooth").join("proposals").join(vault_key(root))
}

fn file_for(root: &Path, id: &str) -> PathBuf {
    directory(root).join(format!("{id}.json"))
}

pub fn list(root: &Path) -> Vec<Proposal> {
    let mut proposals: Vec<Proposal> = std::fs::read_dir(directory(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<Proposal>(&text).ok())
        .collect();
    proposals.sort_by_key(|p| p.created);
    proposals
}

pub fn for_path(root: &Path, path: &str) -> Option<Proposal> {
    list(root).into_iter().rev().find(|p| p.path == path)
}

pub fn remove(root: &Path, id: &str) {
    let _ = std::fs::remove_file(file_for(root, id));
}

pub fn stamp(root: &Path) -> u64 {
    std::fs::read_dir(directory(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let modified = e.metadata().ok()?.modified().ok()?;
            let nanos = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
            Some(nanos ^ e.file_name().len() as u64)
        })
        .fold(0u64, |acc, v| acc.wrapping_add(v))
}

pub fn propose(
    root: &Path,
    path: &str,
    kind: &str,
    summary: &str,
    base: Option<String>,
    content: String,
) -> std::io::Result<Proposal> {
    let previous = for_path(root, path);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let proposal = Proposal {
        id: format!(
            "{now:x}{:04x}{:04x}",
            std::process::id() & 0xffff,
            COUNTER.fetch_add(1, Ordering::Relaxed) & 0xffff
        ),
        path: path.to_string(),
        kind: kind.to_string(),
        summary: match &previous {
            Some(p) if !p.summary.is_empty() && p.summary != summary => format!("{}; {summary}", p.summary),
            _ => summary.to_string(),
        },
        created: now,
        base: previous.as_ref().map(|p| p.base.clone()).unwrap_or(base),
        content,
    };
    let dir = directory(root);
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(format!(".{}.tmp", proposal.id));
    std::fs::write(&temp, serde_json::to_string_pretty(&proposal).unwrap_or_default())?;
    std::fs::rename(&temp, file_for(root, &proposal.id))?;
    if let Some(previous) = previous {
        remove(root, &previous.id);
    }
    Ok(proposal)
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiffLine {
    Same(String),
    Added(String),
    Removed(String),
}

pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];
    let mut out: Vec<DiffLine> = a[..prefix].iter().map(|l| DiffLine::Same(l.to_string())).collect();
    if a_mid.len() * b_mid.len() > 4_000_000 {
        out.extend(a_mid.iter().map(|l| DiffLine::Removed(l.to_string())));
        out.extend(b_mid.iter().map(|l| DiffLine::Added(l.to_string())));
    } else {
        let (n, m) = (a_mid.len(), b_mid.len());
        let mut table = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i][j] = if a_mid[i] == b_mid[j] {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && a_mid[i] == b_mid[j] {
                out.push(DiffLine::Same(a_mid[i].to_string()));
                i += 1;
                j += 1;
            } else if j < m && (i == n || table[i][j + 1] >= table[i + 1][j]) {
                out.push(DiffLine::Added(b_mid[j].to_string()));
                j += 1;
            } else {
                out.push(DiffLine::Removed(a_mid[i].to_string()));
                i += 1;
            }
        }
    }
    out.extend(a[a.len() - suffix..].iter().map(|l| DiffLine::Same(l.to_string())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_lines() {
        let diff = diff_lines("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(
            diff,
            vec![
                DiffLine::Same("a".into()),
                DiffLine::Added("B".into()),
                DiffLine::Removed("b".into()),
                DiffLine::Same("c".into()),
                DiffLine::Added("d".into()),
            ]
        );
    }

    #[test]
    fn stores_and_chains_proposals() {
        let home = std::env::temp_dir().join(format!("sooth-proposals-{}", std::process::id()));
        let vault = home.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        unsafe { std::env::set_var("XDG_DATA_HOME", &home) };
        let first = propose(&vault, "a.md", "note", "primeira", Some("orig".into()), "v1".into()).unwrap();
        let second = propose(&vault, "a.md", "note", "segunda", Some("v1".into()), "v2".into()).unwrap();
        let all = list(&vault);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, second.id);
        assert_eq!(all[0].base.as_deref(), Some("orig"));
        assert_eq!(all[0].summary, "primeira; segunda");
        assert_ne!(first.id, "");
        remove(&vault, &second.id);
        assert!(list(&vault).is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }
}
