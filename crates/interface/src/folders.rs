//! The folder listing behind the interface's file picker (stage DS-42, `05u` #40): trusted
//! Program code that only the built-in picker reaches, through `Env::folders` at the workspace
//! components' install — never a composition. The picker calls `list` through `World::job`, off the
//! Content thread. What the user confirms in the picker still goes through the Stage's gesture gate
//! and is minted by the Program (P-38): listing a folder grants nothing.
//!
//! The folder each requester last chose in ([`Kept`], Elements' EL-49) is kept across restarts in
//! `<data>/picker-folders.json`: read at start into `Model::last_folders`, written on a thread of
//! its own after `Op::FolderChosen` (P-59).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lince_workspace::picker::{Entry, Folders, Place};

/// The local file system's places and folders.
#[derive(Debug, Default)]
pub struct LocalFolders;

/// The user's folders the picker offers after home, by their XDG names, where they exist.
const XDG: [(&str, &str); 6] = [
    ("XDG_DOCUMENTS_DIR", "Documents"),
    ("XDG_DOWNLOAD_DIR", "Downloads"),
    ("XDG_PICTURES_DIR", "Pictures"),
    ("XDG_MUSIC_DIR", "Music"),
    ("XDG_VIDEOS_DIR", "Videos"),
    ("XDG_DESKTOP_DIR", "Desktop"),
];

/// A user folder: its XDG variable, else `~/<name>`.
fn user_dir(home: &Path, var: &str, name: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(name))
}

/// Mounted volumes: the mount points under `/run/media`, `/media` and `/mnt` from the mount table.
fn volumes() -> Vec<Place> {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
        return Vec::new();
    };
    let mut out: Vec<Place> = mounts
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|p| p.replace("\\040", " "))
        .filter(|p| {
            ["/run/media/", "/media/", "/mnt/"]
                .iter()
                .any(|root| p.starts_with(root))
        })
        .map(|p| {
            let path = PathBuf::from(&p);
            let name = path
                .file_name()
                .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned());
            Place {
                name: Arc::from(name),
                path,
            }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

impl Folders for LocalFolders {
    fn places(&self) -> Vec<Place> {
        let mut out = Vec::new();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            out.push(Place {
                name: Arc::from("Home"),
                path: home.clone(),
            });
            for (var, name) in XDG {
                let p = user_dir(&home, var, name);
                if p != home && p.is_dir() {
                    out.push(Place {
                        name: Arc::from(name),
                        path: p,
                    });
                }
            }
        }
        out.push(Place {
            name: Arc::from("Computer"),
            path: PathBuf::from("/"),
        });
        out.extend(volumes());
        out
    }

    fn list(&self, dir: &Path) -> Result<Vec<Entry>, String> {
        let rd = std::fs::read_dir(dir)
            .map_err(|e| format!("{} cannot be opened: {e}", dir.display()))?;
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let secs = |m: &std::fs::Metadata| {
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs() as i64)
            };
            let (folder, size, modified) = match std::fs::metadata(entry.path()) {
                Ok(m) => (m.is_dir(), if m.is_dir() { 0 } else { m.len() }, secs(&m)),
                Err(_) => (false, 0, entry.metadata().map_or(0, |m| secs(&m))),
            };
            out.push(Entry {
                name: Arc::from(name),
                folder,
                size,
                modified,
            });
        }
        Ok(out)
    }
}

/// The file holding the folders last chosen in the picker (EL-49), in the data directory.
pub const KEPT_FILE: &str = "picker-folders.json";

/// Requesters whose last folder is kept: the most recent ones.
pub const KEPT_FOLDERS: usize = 32;

/// A kept file larger than this is not read (32 entries need far less).
const KEPT_LIMIT: u64 = 64 << 10;

/// The folder each requester last chose in, most recent first (Elements' EL-49: read at start
/// into `Model::last_folders`, `Op::FolderChosen` kept).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept(Vec<(Arc<str>, PathBuf)>);

impl Kept {
    /// The kept folders in `path`: empty when there is none or it does not read; entries with an
    /// empty requester or a relative folder are left out, a requester's later entries too, and
    /// those past the first [`KEPT_FOLDERS`].
    pub fn read(path: &Path) -> Kept {
        let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= KEPT_LIMIT);
        let value: serde_json::Value = small
            .then(|| std::fs::read(path).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut kept = Kept::default();
        for e in value.as_array().map(Vec::as_slice).unwrap_or_default() {
            let (Some(r), Some(f)) = (e["requester"].as_str(), e["folder"].as_str()) else {
                continue;
            };
            let folder = PathBuf::from(f);
            if r.is_empty() || !folder.is_absolute() || kept.0.iter().any(|(k, _)| &**k == r) {
                continue;
            }
            kept.0.push((Arc::from(r), folder));
            if kept.0.len() == KEPT_FOLDERS {
                break;
            }
        }
        kept
    }

    /// `requester` chose in `folder`: first, its earlier entry gone, the oldest past
    /// [`KEPT_FOLDERS`] dropped. A folder whose path is not UTF-8 is not kept (the file is JSON).
    pub fn chosen(&mut self, requester: Arc<str>, folder: PathBuf) -> bool {
        if folder.to_str().is_none() || !folder.is_absolute() {
            return false;
        }
        self.0.retain(|(r, _)| *r != requester);
        self.0.insert(0, (requester, folder));
        self.0.truncate(KEPT_FOLDERS);
        true
    }

    /// As a map from requester to folder (the workspace components' model holds them so).
    pub fn map<C: FromIterator<(Arc<str>, PathBuf)>>(&self) -> C {
        self.0.iter().cloned().collect()
    }

    fn encode(&self) -> Vec<u8> {
        let list: Vec<serde_json::Value> = self
            .0
            .iter()
            .map(|(r, f)| serde_json::json!({ "requester": &**r, "folder": f.to_string_lossy() }))
            .collect();
        serde_json::to_vec(&list).unwrap_or_default()
    }
}

/// Writes the kept folders on a thread of its own, atomically (a file beside it, synced, renamed
/// over it, the directory synced); a newer list waiting replaces an older one not written yet.
#[derive(Clone, Debug)]
pub struct KeptWriter {
    tx: std::sync::mpsc::Sender<Kept>,
}

impl KeptWriter {
    /// Starts the writer for `path`; `lower` runs first on its thread (file work never competes
    /// with the frontend, `05n` §7).
    pub fn spawn(path: PathBuf, lower: Box<dyn FnOnce() + Send>) -> std::io::Result<KeptWriter> {
        let (tx, rx) = std::sync::mpsc::channel::<Kept>();
        std::thread::Builder::new()
            .name("picker-folders".into())
            .spawn(move || {
                lower();
                while let Ok(mut kept) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        kept = newer;
                    }
                    if let Err(e) = write_atomically(&path, &kept.encode()) {
                        eprintln!(
                            "lince-interface: the picker's last folders could not be kept: {e}"
                        );
                    }
                }
            })?;
        Ok(KeptWriter { tx })
    }

    pub fn save(&self, kept: Kept) {
        let _ = self.tx.send(kept);
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the file has no directory"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_files_and_folders_with_links_as_their_targets() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("a.txt"), b"hello").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("sub"), dir.path().join("link-to-sub")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("gone"), dir.path().join("broken")).unwrap();
        let mut list = LocalFolders.list(dir.path()).expect("listed");
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let seen: Vec<(&str, bool, u64)> =
            list.iter().map(|e| (&*e.name, e.folder, e.size)).collect();
        assert_eq!(
            seen,
            [
                ("a.txt", false, 5),
                ("broken", false, 0),
                ("link-to-sub", true, 0),
                ("sub", true, 0)
            ]
        );
        assert!(
            list.iter()
                .find(|e| &*e.name == "a.txt")
                .is_some_and(|e| e.modified > 0)
        );
        assert!(
            LocalFolders
                .list(&dir.path().join("missing"))
                .unwrap_err()
                .contains("cannot be opened")
        );
    }

    #[test]
    fn kept_folders_are_the_most_recent_requesters_and_survive_a_restart() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join(KEPT_FILE);
        assert_eq!(Kept::read(&file), Kept::default(), "no file: nothing kept");
        let mut kept = Kept::default();
        for i in 0..KEPT_FOLDERS + 3 {
            assert!(kept.chosen(
                Arc::from(format!("req-{i}")),
                PathBuf::from(format!("/data/{i}"))
            ));
        }
        assert!(
            kept.chosen(Arc::from("req-5"), PathBuf::from("/data/again")),
            "chosen again: first"
        );
        assert!(
            !kept.chosen(Arc::from("rel"), PathBuf::from("relative/path")),
            "a relative folder is not kept"
        );
        let map: std::collections::HashMap<Arc<str>, PathBuf> = kept.map();
        assert_eq!(map.len(), KEPT_FOLDERS);
        assert_eq!(
            map.get("req-5").map(PathBuf::as_path),
            Some(Path::new("/data/again"))
        );
        assert!(
            !map.contains_key("req-0") && !map.contains_key("req-2") && map.contains_key("req-3"),
            "the three oldest went"
        );
        let writer = KeptWriter::spawn(file.clone(), Box::new(|| {})).expect("writer");
        writer.save(kept.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while Kept::read(&file) != kept && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(Kept::read(&file), kept);
        assert!(
            !dir.path().join("picker-folders.json.tmp").exists(),
            "the file beside it was renamed"
        );
        std::fs::write(&file, br#"[{"requester":"a","folder":"/x"},{"requester":"a","folder":"/y"},{"requester":"","folder":"/z"},{"requester":"b","folder":"rel"},{"requester":"c"},{"requester":"d","folder":"/w"}]"#).unwrap();
        let read: std::collections::HashMap<Arc<str>, PathBuf> = Kept::read(&file).map();
        assert_eq!(read.len(), 2);
        assert_eq!(
            read.get("a").map(PathBuf::as_path),
            Some(Path::new("/x")),
            "a requester's first entry"
        );
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(Kept::read(&file), Kept::default());
    }

    #[test]
    fn places_start_at_home_and_include_the_root() {
        let places = LocalFolders.places();
        if std::env::var_os("HOME").is_some() {
            assert_eq!(&*places[0].name, "Home");
        }
        assert!(places.iter().any(|p| p.path == Path::new("/")));
    }
}
