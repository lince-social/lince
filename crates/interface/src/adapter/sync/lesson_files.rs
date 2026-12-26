use super::*;
use std::io::{Read, Seek, Write};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

const SLUG: &str = "practice-disk-note";
const PROTEIN: &str = "practice-file-selection";
const NAME: &str = "Practice disk note.md";
const ORIGINAL: &str = "This note was exported from the disposable practice Cell.";
const EDITED: &str = "I edited the exported practice file.";

pub(super) async fn apply(
    cell: &CellRuntime,
    sessions: &Sessions,
    edit: bool,
) -> Result<Value, String> {
    #[cfg(unix)]
    use rustix::fs::{Mode, OFlags, openat};
    let root = sessions
        .1
        .as_ref()
        .ok_or("Open the lesson in its sample workspace")?;
    let mut state = sessions.2.lock().await;
    if root.canonicalize().map_err(strerr)? != *root {
        return Err("The sample directory changed".into());
    }
    let dir = root.join("record-files");
    if !edit && !dir.exists() {
        std::fs::create_dir(&dir).map_err(strerr)?;
    }
    if dir.canonicalize().map_err(strerr)? != dir {
        return Err("The sample export directory changed".into());
    }
    let directory = crate::private::root(&dir).map_err(strerr)?;
    for entry in std::fs::read_dir(&dir).map_err(strerr)? {
        let entry = entry.map_err(strerr)?;
        #[cfg(unix)]
        let single = entry.metadata().map_err(strerr)?.nlink() == 1;
        #[cfg(windows)]
        let single = one_link(
            &crate::private::read(
                &directory,
                entry.file_name().to_str().ok_or("Invalid export name")?,
            )
            .map_err(strerr)?,
        )?;
        if !entry.file_type().map_err(strerr)?.is_file() || !single {
            return Err("The sample export contains a non-file entry".into());
        }
    }
    let organ = store::organs::ensure_local(&cell.store.pool, "")
        .await
        .map_err(strerr)?;
    let existing = store::records::resolve_uid(&cell.store.pool, SLUG)
        .await
        .map_err(strerr)?;
    let uid = match existing {
        Some(uid) => uid,
        None if !edit => cell
            .engine
            .act(
                Action::CreateRecord {
                    slug: Some(SLUG.into()),
                    kind: nucleus::RecordKind::Plain,
                    head: "Practice disk note".into(),
                    body: ORIGINAL.into(),
                    quantity: 1.0,
                },
                None,
            )
            .await
            .map_err(strerr)?
            .created
            .ok_or("Sample Record creation was not confirmed")?,
        None => return Err("Export the practice Record first".into()),
    };
    let protein = match store::records::resolve_uid(&cell.store.pool, PROTEIN)
        .await
        .map_err(strerr)?
    {
        Some(uid) => uid,
        None if !edit => cell
            .engine
            .act(
                Action::SaveProtein {
                    slug: PROTEIN.into(),
                    head: "Only the practice disk note".into(),
                    ast: json!({"source":"record","where":[{"uid_eq":uid}]}),
                },
                None,
            )
            .await
            .map_err(strerr)?
            .created
            .ok_or("Practice Protein creation was not confirmed")?,
        None => return Err("Export the practice Record first".into()),
    };
    if !edit {
        act(
            cell,
            Action::ConfigureFileSync {
                interval_secs: None,
                protein,
                path: dir.to_str().ok_or("Choose a UTF-8 sample folder")?.into(),
                format: engine::file_sync::FileFormat::Markdown,
                enabled: true,
            },
        )
        .await?;
    } else {
        let cfg = store::records::get_extension(&cell.store.pool, &organ.uid, "lince.file_sync")
            .await
            .map_err(strerr)?
            .unwrap_or_default();
        if cfg["enabled"] != true
            || cfg["protein"] != protein
            || cfg["path"].as_str() != dir.to_str()
        {
            return Err("Enable the selected practice export before editing".into());
        }
        #[cfg(unix)]
        let fd = openat(
            &directory,
            NAME,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(strerr)?;
        #[cfg(windows)]
        let fd = crate::private::open(&directory, NAME, true).map_err(strerr)?;
        let mut file = std::fs::File::from(fd);
        let metadata = file.metadata().map_err(strerr)?;
        #[cfg(unix)]
        let single = metadata.nlink() == 1;
        #[cfg(windows)]
        let single = one_link(&file)?;
        if !metadata.is_file() || !single || metadata.len() > 1_048_576 {
            return Err("The practice file changed type or size".into());
        }
        let mut previous = String::new();
        (&mut file)
            .take(1_048_577)
            .read_to_string(&mut previous)
            .map_err(strerr)?;
        if !previous.contains(ORIGINAL) && previous != EDITED {
            return Err(
                "The exported example has another edit; review it before applying the lesson edit"
                    .into(),
            );
        }
        file.rewind().map_err(strerr)?;
        file.set_len(0).map_err(strerr)?;
        file.write_all(EDITED.as_bytes()).map_err(strerr)?;
        file.sync_all().map_err(strerr)?;
    }
    let report = cell
        .engine
        .file_sync_tick(&dir, &organ.uid, &mut state)
        .await
        .map_err(strerr)?;
    if !report.conflicts.is_empty() {
        return Err("Resolve the practice file conflict first".into());
    }
    let record = store::records::get(&cell.store.pool, &uid)
        .await
        .map_err(strerr)?
        .ok_or("The sample Record is unavailable")?;
    #[cfg(unix)]
    let fd = openat(
        &directory,
        NAME,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(strerr)?;
    #[cfg(windows)]
    let fd = crate::private::read(&directory, NAME).map_err(strerr)?;
    let mut body = String::new();
    std::fs::File::from(fd)
        .take(1_048_577)
        .read_to_string(&mut body)
        .map_err(strerr)?;
    let confirmed = if edit {
        body == EDITED && record.body == EDITED
    } else {
        !body.is_empty() && body.contains(record.body.as_str())
    };
    if !confirmed {
        return Err("The practice file and Record have not reconciled".into());
    }
    Ok(json!({"confirmed":true,"record":uid}))
}

#[cfg(windows)]
fn one_link(file: &std::fs::File) -> Result<bool, String> {
    use cap_primitives::fs::{_WindowsByHandle, Metadata};
    Ok(Metadata::from_file(file).map_err(strerr)?.number_of_links() == Some(1))
}
