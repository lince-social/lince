use super::*;
use nucleus::canvas::declaration::{MAX_SOURCE, Project};
use std::collections::BTreeMap;
use utils::owner_backup::{MAX_ARCHIVE_BYTES, MAX_WORKSPACE_BYTES, open_archive_into_staging};

type Projects = BTreeMap<String, Project>;
type Roots = BTreeMap<String, String>;

const MAX_PROJECTS: usize = 256;

fn text(root: &Path, name: &str) -> io::Result<String> {
    let limit = if name.ends_with(".base") {
        Project::MAX_BYTES * 2 + 4096
    } else {
        MAX_SOURCE
    } as u64;
    let file = regular_file(&root.join(name), limit)?;
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(invalid("Workspace files must be private regular files"));
        }
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 != metadata.len() {
        return Err(invalid("Workspace source changed during capture"));
    }
    Ok(text)
}

fn accepted(root: &Path, uid: &str) -> io::Result<Option<PathBuf>> {
    let dir = root.join(".accepted");
    match fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.is_dir() => (),
        Ok(_) => return Err(invalid("Expected a private checkpoint directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let path = plain_path(&dir)?;
    match fs::symlink_metadata(path.join(format!("{}.base", &uid[2..]))) {
        Ok(metadata) if metadata.is_file() => Ok(Some(path)),
        Ok(_) => Err(invalid("Expected a regular checkpoint file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn verify_baseline(root: &Path, uid: &str, project: &Project) -> io::Result<()> {
    let dir = accepted(root, uid)?.ok_or_else(|| invalid("Workspace baseline disappeared"))?;
    let raw = text(&dir, &format!("{}.base", &uid[2..]))?;
    let matches = if project.parts.is_empty() {
        raw == project.root
    } else {
        raw == serde_json::to_string(project)?
    };
    if !matches {
        return Err(invalid(
            "Review renamed workspace changes before backing them up",
        ));
    }
    Ok(())
}

fn manifests(root: &Path) -> io::Result<Roots> {
    let mut paths = Roots::new();
    let mut loose = 0;
    let mut remaining = MAX_WORKSPACE_BYTES;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let uid = if let Some(id) = name
            .strip_prefix("Workspace-")
            .and_then(|n| n.strip_suffix(".lingua"))
        {
            format!("r_{id}")
        } else if Project::renamed(&name) && entry.file_type()?.is_file() {
            loose += 1;
            if loose > MAX_PROJECTS {
                return Err(invalid("Too many renamed workspace files"));
            }
            let source = text(root, &name)?;
            remaining = remaining
                .checked_sub(source.len() as u64)
                .ok_or_else(|| invalid("Renamed workspace files exceed the backup limit"))?;
            let Ok(uid) = Project::root_uid(&source) else {
                continue;
            };
            if accepted(root, &uid)?.is_none() {
                continue;
            }
            uid
        } else {
            continue;
        };
        if !nucleus::valid_uid(&uid, "r")
            || paths.insert(uid, name).is_some()
            || paths.len() > MAX_PROJECTS
        {
            return Err(invalid(
                "Invalid, ambiguous or oversized workspace inventory",
            ));
        }
    }
    Ok(paths)
}

fn filename_for(uid: &str) -> String {
    format!("Workspace-{}.lingua", &uid[2..])
}

fn collect(data: &Path) -> io::Result<(Projects, Roots)> {
    let root = data.join("workspaces");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.is_dir() => (),
        Ok(_) => return Err(invalid("Expected an ordinary workspace directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error),
    }
    let root = plain_path(&root)?;
    let paths = manifests(&root)?;
    let mut projects = Projects::new();
    let mut remaining = MAX_WORKSPACE_BYTES;
    for (uid, path) in &paths {
        let read = |name: &str| text(&root, name);
        let document = read(path)?;
        let (project, definition) =
            Project::read(document, |name| read(name).map_err(|e| e.to_string()))
                .map_err(io::Error::other)?;
        project
            .check_transfer(&definition)
            .map_err(io::Error::other)?;
        if definition.uid != *uid {
            return Err(invalid("Wrong workspace identity for this file"));
        }
        for source in std::iter::once(&project.root).chain(project.parts.values()) {
            remaining = remaining
                .checked_sub(source.len() as u64)
                .ok_or_else(|| invalid("Saved workspaces exceed the 128 MiB backup limit"))?;
        }
        projects.insert(uid.clone(), project);
    }
    for (uid, project) in &projects {
        if Project::renamed(&paths[uid]) {
            verify_baseline(&root, uid, project)?;
        }
        if text(&root, &paths[uid])? != project.root {
            return Err(invalid("Workspace changed during capture"));
        }
        for (name, source) in &project.parts {
            if text(&root, name)? != *source {
                return Err(invalid("Workspace part changed during capture"));
            }
        }
    }
    if paths != manifests(&root)? {
        return Err(invalid("Workspace inventory changed during capture"));
    }
    Ok((projects, paths))
}

pub(crate) fn transfer_files(data: &Path) -> io::Result<BTreeMap<String, String>> {
    let (projects, roots) = collect(data)?;
    let mut names = BTreeMap::new();
    for (uid, project) in projects {
        names.insert(
            format!("workspaces/{}", filename_for(&uid)),
            format!("workspaces/{}", roots[&uid]),
        );
        for name in project.parts.keys() {
            let file = format!("workspaces/{name}");
            names.insert(file.clone(), file);
        }
    }
    Ok(names)
}

pub(super) fn capture(data: &Path) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let (projects, _) = collect(data)?;
    if projects.is_empty() {
        return Ok(None);
    }
    if nucleus::json::encoded_len(&projects).map_err(io::Error::other)? as u64 > MAX_WORKSPACE_BYTES
    {
        return Err(invalid("Saved workspaces exceed the 128 MiB backup limit"));
    }
    Ok(Some(Zeroizing::new(serde_json::to_vec(&projects)?)))
}

pub fn open_workspaces(archive: &Path, passphrase: &Passphrase) -> io::Result<Vec<Project>> {
    let mut file = regular_file(&plain_path(archive)?, MAX_ARCHIVE_BYTES)?;
    let mut bytes = Zeroizing::new(Vec::<u8>::new());
    let mut output = Some(&mut *bytes);
    open_archive_into_staging(
        &mut file,
        passphrase.expose(),
        |entry| -> io::Result<Box<dyn Write + '_>> {
            if entry.kind == FileKind::WorkspaceProjects {
                let writer = output
                    .take()
                    .ok_or_else(|| invalid("Duplicate workspaces"))?;
                Ok(Box::new(writer))
            } else {
                Ok(Box::new(io::sink()))
            }
        },
    )?;
    if bytes.is_empty() {
        return Err(invalid("This backup has no saved Lingua workspaces"));
    }
    let projects: Projects = serde_json::from_slice(&bytes)?;
    if projects.is_empty() || projects.len() > MAX_PROJECTS {
        return Err(invalid("Invalid workspace inventory in backup"));
    }
    let mut restored = Vec::new();
    for (uid, project) in projects {
        let definition = project.definition().map_err(io::Error::other)?;
        project
            .check_transfer(&definition)
            .map_err(io::Error::other)?;
        if definition.uid != uid {
            return Err(invalid("Invalid workspace identity in backup"));
        }
        restored.push(project);
    }
    Ok(restored)
}
