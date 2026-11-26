//! The folder listing behind the interface's file picker (stage DS-42, `05u` #40): trusted
//! Program code that only the built-in picker reaches, through `Env::folders` at the workspace
//! tools' install — never a composition. The picker calls `list` through `World::job`, off the
//! Content thread. What the user confirms in the picker still goes through the Stage's gesture gate
//! and is minted by the Program (P-38): listing a folder grants nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lince_tools_workspace::picker::{Entry, Folders, Place};

/// The local file system's places and folders.
#[derive(Debug, Default)]
pub struct LocalFolders;

/// The user's folders the picker offers after home, by their XDG names, where they exist.
const XDG: [(&str, &str); 6] = [("XDG_DOCUMENTS_DIR", "Documents"), ("XDG_DOWNLOAD_DIR", "Downloads"), ("XDG_PICTURES_DIR", "Pictures"), ("XDG_MUSIC_DIR", "Music"), ("XDG_VIDEOS_DIR", "Videos"), ("XDG_DESKTOP_DIR", "Desktop")];

/// A user folder: its XDG variable, else `~/<name>`.
fn user_dir(home: &Path, var: &str, name: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| home.join(name))
}

/// Mounted volumes: the mount points under `/run/media`, `/media` and `/mnt` from the mount table.
fn volumes() -> Vec<Place> {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else { return Vec::new() };
    let mut out: Vec<Place> = mounts
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|p| p.replace("\\040", " "))
        .filter(|p| ["/run/media/", "/media/", "/mnt/"].iter().any(|root| p.starts_with(root)))
        .map(|p| {
            let path = PathBuf::from(&p);
            let name = path.file_name().map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned());
            Place { name: Arc::from(name), path }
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
            out.push(Place { name: Arc::from("Home"), path: home.clone() });
            for (var, name) in XDG {
                let p = user_dir(&home, var, name);
                if p != home && p.is_dir() {
                    out.push(Place { name: Arc::from(name), path: p });
                }
            }
        }
        out.push(Place { name: Arc::from("Computer"), path: PathBuf::from("/") });
        out.extend(volumes());
        out
    }

    fn list(&self, dir: &Path) -> Result<Vec<Entry>, String> {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("{} cannot be opened: {e}", dir.display()))?;
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // A link counts as what it points to; a broken one as a file of no size.
            let secs = |m: &std::fs::Metadata| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            let (folder, size, modified) = match std::fs::metadata(entry.path()) {
                Ok(m) => (m.is_dir(), if m.is_dir() { 0 } else { m.len() }, secs(&m)),
                Err(_) => (false, 0, entry.metadata().map_or(0, |m| secs(&m))),
            };
            out.push(Entry { name: Arc::from(name), folder, size, modified });
        }
        Ok(out)
    }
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
        let seen: Vec<(&str, bool, u64)> = list.iter().map(|e| (&*e.name, e.folder, e.size)).collect();
        assert_eq!(seen, [("a.txt", false, 5), ("broken", false, 0), ("link-to-sub", true, 0), ("sub", true, 0)]);
        assert!(list.iter().find(|e| &*e.name == "a.txt").is_some_and(|e| e.modified > 0));
        assert!(LocalFolders.list(&dir.path().join("missing")).unwrap_err().contains("cannot be opened"));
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
