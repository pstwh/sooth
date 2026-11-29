use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Audio,
    ImportedAudio,
    Screens,
    Transcripts,
    Trash,
    Vault,
    Cache,
    Other,
}

impl Part {
    pub const ALL: [Part; 8] = [
        Part::Audio,
        Part::ImportedAudio,
        Part::Screens,
        Part::Transcripts,
        Part::Trash,
        Part::Vault,
        Part::Cache,
        Part::Other,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slice {
    pub bytes: u64,
    pub items: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub audio: Slice,
    pub imported_audio: Slice,
    pub screens: Slice,
    pub transcripts: Slice,
    pub trash: Slice,
    pub vault: Slice,
    pub cache: Slice,
    pub other: Slice,
    pub free: Option<u64>,
}

impl Usage {
    pub fn slice(&self, part: Part) -> Slice {
        match part {
            Part::Audio => self.audio,
            Part::ImportedAudio => self.imported_audio,
            Part::Screens => self.screens,
            Part::Transcripts => self.transcripts,
            Part::Trash => self.trash,
            Part::Vault => self.vault,
            Part::Cache => self.cache,
            Part::Other => self.other,
        }
    }

    pub fn total(&self) -> u64 {
        Part::ALL.iter().map(|part| self.slice(*part).bytes).sum()
    }
}

pub struct Locations {
    pub data_dir: PathBuf,
    pub recordings: PathBuf,
    pub cache: PathBuf,
    pub vault: Option<Slice>,
    pub imported_audio: Vec<PathBuf>,
}

fn walk(dir: &Path, visit: &mut impl FnMut(&Path, u64)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, visit);
        } else if kind.is_file()
            && let Ok(meta) = entry.metadata()
        {
            visit(&path, meta.len());
        }
    }
}

fn is_frame(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "frames")
}

pub fn measure(locations: &Locations) -> Usage {
    let mut usage = Usage::default();
    let trash = locations.recordings.join(".trash");
    let mut recordings: HashSet<PathBuf> = HashSet::new();
    let mut trashed: HashSet<PathBuf> = HashSet::new();
    let mut add = |path: &Path, bytes: u64| {
        if path.starts_with(&trash) {
            if let Some(id) = path.strip_prefix(&trash).ok().and_then(|rest| rest.components().next()) {
                trashed.insert(trash.join(id));
            }
            usage.trash.bytes += bytes;
            return;
        }
        if path.starts_with(&locations.recordings) {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let slice = if is_frame(path) {
                &mut usage.screens
            } else if name == sooth_recordings::TRANSCRIPT_FILE {
                &mut usage.transcripts
            } else if name.ends_with(".json") {
                &mut usage.other
            } else {
                if let Some(dir) = path.parent() {
                    recordings.insert(dir.to_path_buf());
                }
                usage.audio.bytes += bytes;
                return;
            };
            slice.bytes += bytes;
            slice.items += 1;
            return;
        }
        let slice = if path.starts_with(&locations.cache) {
            &mut usage.cache
        } else {
            &mut usage.other
        };
        slice.bytes += bytes;
        slice.items += 1;
    };
    walk(&locations.data_dir, &mut add);
    if !locations.recordings.starts_with(&locations.data_dir) {
        walk(&locations.recordings, &mut add);
    }
    usage.audio.items = recordings.len() as u64;
    usage.trash.items = trashed.len() as u64;
    let mut seen = HashSet::new();
    for path in &locations.imported_audio {
        if path.starts_with(&locations.recordings) || !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(path) {
            usage.imported_audio.bytes += meta.len();
            usage.imported_audio.items += 1;
        }
    }
    usage.vault = locations.vault.unwrap_or_default();
    usage.free = sooth_screen::free_bytes(&locations.data_dir);
    usage
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn splits_the_data_folder_into_parts() {
        let root = std::env::temp_dir().join(format!("sooth-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let recordings = data.join("recordings");
        let external = root.join("legacy/session.ogg");
        write(&recordings.join("20261127-090000/audio.ogg"), 900);
        write(&recordings.join("20261127-090000/session.json"), 40);
        write(&recordings.join("20261127-090000/transcript.md"), 120);
        write(&recordings.join("20261127-090000/frames/0001.webp"), 200);
        write(&recordings.join("20261127-090000/frames/0002.webp"), 300);
        write(&recordings.join("20261128-100000/mic.ogg"), 500);
        write(&recordings.join(".trash/20261101-080000/audio.ogg"), 700);
        write(&data.join("cache/peaks/a.json"), 30);
        write(&data.join("plugins/libsooth_x.so"), 60);
        write(&external, 1_000);
        let usage = measure(&Locations {
            data_dir: data.clone(),
            recordings: recordings.clone(),
            cache: data.join("cache"),
            vault: Some(Slice { bytes: 5_000, items: 3 }),
            imported_audio: vec![external.clone(), external, recordings.join("20261128-100000/mic.ogg")],
        });
        assert_eq!(usage.audio, Slice { bytes: 1_400, items: 2 });
        assert_eq!(usage.screens, Slice { bytes: 500, items: 2 });
        assert_eq!(usage.transcripts, Slice { bytes: 120, items: 1 });
        assert_eq!(usage.trash, Slice { bytes: 700, items: 1 });
        assert_eq!(usage.imported_audio, Slice { bytes: 1_000, items: 1 });
        assert_eq!(usage.cache, Slice { bytes: 30, items: 1 });
        assert_eq!(usage.other, Slice { bytes: 100, items: 2 });
        assert_eq!(usage.vault.bytes, 5_000);
        assert_eq!(usage.total(), 8_850);
        std::fs::remove_dir_all(root).unwrap();
    }
}
