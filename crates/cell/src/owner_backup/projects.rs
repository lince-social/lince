use super::*;
use nucleus::canvas::declaration::{MAX_SOURCE, Project};
use std::collections::{BTreeMap, BTreeSet};
use utils::owner_backup::{MAX_ARCHIVE_BYTES, MAX_WORKSPACE_BYTES, open_archive_into_staging};

type Projects = BTreeMap<String, Project>;

const MAX_PROJECTS: usize = 256;

fn text(root: &Path, name: &str) -> io::Result<String> {
    let file = regular_file(&root.join(name), MAX_SOURCE as u64)?;
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(invalid("Workspace files must be private regular files"));
        }
    }
    let mut text = String::new();
    file.take(MAX_SOURCE as u64 + 1).read_to_string(&mut text)?;
    if text.len() as u64 != metadata.len() {
        return Err(invalid("Workspace source changed during capture"));
    }
    Ok(text)
}

fn manifests(root: &Path) -> io::Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|n| n.strip_prefix("Workspace-"))
            .and_then(|n| n.strip_suffix(".lingua"))
        else {
            continue;
        };
        let uid = format!("r_{id}");
        if !nucleus::valid_uid(&uid, "r") || !ids.insert(uid) || ids.len() > MAX_PROJECTS {
            return Err(invalid("Invalid or oversized workspace inventory"));
        }
    }
    Ok(ids)
}

fn filename_for(uid: &str) -> String {
    format!("Workspace-{}.lingua", &uid[2..])
}

fn collect(data: &Path) -> io::Result<Projects> {
    let root = data.join("workspaces");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.is_dir() => (),
        Ok(_) => return Err(invalid("Expected an ordinary workspace directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Projects::new()),
        Err(error) => return Err(error),
    }
    let root = plain_path(&root)?;
    let ids = manifests(&root)?;
    let mut projects = Projects::new();
    let mut remaining = MAX_WORKSPACE_BYTES;
    for uid in &ids {
        let read = |name: &str| text(&root, name);
        let document = read(&filename_for(uid))?;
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
        if text(&root, &filename_for(uid))? != project.root {
            return Err(invalid("Workspace changed during capture"));
        }
        for (name, source) in &project.parts {
            if text(&root, name)? != *source {
                return Err(invalid("Workspace part changed during capture"));
            }
        }
    }
    if ids != manifests(&root)? {
        return Err(invalid("Workspace inventory changed during capture"));
    }
    Ok(projects)
}

pub(crate) fn transfer_files(data: &Path) -> io::Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for (uid, project) in collect(data)? {
        names.insert(format!("workspaces/{}", filename_for(&uid)));
        names.extend(
            project
                .parts
                .keys()
                .map(|name| format!("workspaces/{name}")),
        );
    }
    Ok(names)
}

pub(super) fn capture(data: &Path, stage: &Path) -> io::Result<()> {
    let projects = collect(data)?;
    if projects.is_empty() {
        return Ok(());
    }
    if nucleus::json::encoded_len(&projects).map_err(io::Error::other)? as u64 > MAX_WORKSPACE_BYTES
    {
        return Err(invalid("Saved workspaces exceed the 128 MiB backup limit"));
    }
    let bytes = Zeroizing::new(serde_json::to_vec(&projects)?);
    private_write(&stage.join(filename(FileKind::WorkspaceProjects)), &bytes)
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
