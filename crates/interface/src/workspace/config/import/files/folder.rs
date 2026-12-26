use super::*;
use nucleus::canvas::declaration::{MAX_SOURCE, Project};
use std::fs::File;

fn eligible(name: &str) -> bool {
    Project::renamed(name)
        || name
            .strip_prefix("Workspace-")
            .and_then(|id| id.strip_suffix(".lingua"))
            .is_some_and(|id| nucleus::valid_uid(&format!("r_{id}"), "r"))
}

fn directory(path: &Path) -> Result<File, String> {
    if path.canonicalize().map_err(|e| e.to_string())? != path {
        return Err("The workspace folder moved.".into());
    }
    private::root(path).map_err(|e| e.to_string())
}

pub(super) fn roots(path: &Path) -> Result<Vec<String>, String> {
    let _dir = directory(path)?;
    let mut names = Vec::new();
    let children = std::fs::read_dir(path).map_err(|e| e.to_string())?;
    for (index, entry) in children.enumerate() {
        if index >= 65536 {
            return Err("Choose a smaller workspace folder.".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !eligible(&name) || !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        if names.len() >= 256 {
            return Err("Choose a folder with at most 256 workspace definitions.".into());
        }
        names.push(name);
    }
    if names.is_empty() {
        return Err("Choose a folder with a .lingua workspace definition.".into());
    }
    names.sort_unstable();
    Ok(names)
}

pub(super) fn path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if !eligible(name) {
        return Err("Choose a workspace file directly inside the picked folder.".into());
    }
    Ok(dir.join(name))
}

struct Reader {
    dir: File,
    remaining: usize,
}

impl Reader {
    fn open(dir: &Path, root: &str, remaining: usize) -> Result<(String, Self), String> {
        path(dir, root)?;
        let mut reader = Self {
            dir: directory(dir)?,
            remaining,
        };
        Ok((reader.read(root)?, reader))
    }

    fn read(&mut self, name: &str) -> Result<String, String> {
        let file = private::read(&self.dir, name)
            .map_err(|_| format!("Missing workspace file {name}."))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.len() > MAX_SOURCE as u64 {
            return Err("Expected a bounded, ordinary workspace file.".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() != 1 {
                return Err("Choose workspace files without hard links.".into());
            }
        }
        let mut text = String::new();
        file.take(self.remaining.min(MAX_SOURCE) as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        self.remaining = self
            .remaining
            .checked_sub(text.len())
            .ok_or("The project exceeds its size limit. Private copies are limited to 256 KiB.")?;
        if text.len() as u64 != metadata.len() {
            return Err("The workspace changed while reading. Review again.".into());
        }
        Ok(text)
    }
}

fn digest(project: &Project) -> Result<[u8; 32], String> {
    if project.parts.is_empty() {
        Ok(*blake3::hash(project.root.as_bytes()).as_bytes())
    } else {
        nucleus::json::sha256(project).map_err(|e| e.to_string())
    }
}

pub(super) fn fingerprint(path: &Path, name: &str) -> Result<[u8; 32], String> {
    let (root, mut reader) = Reader::open(path, name, Project::MAX_BYTES)?;
    let (project, _) = Project::read(root, |part| reader.read(part))?;
    digest(&project)
}

pub(super) fn review(path: &Path, name: &str) -> Result<(Template, [u8; 32]), String> {
    let (root, mut reader) = Reader::open(path, name, api::MAX_BYTES)?;
    let (project, template) = Template::read(root, |part| reader.read(part))?;
    Ok((template, digest(&project)?))
}
