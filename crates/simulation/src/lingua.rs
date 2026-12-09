// non-lean-yet

use std::collections::BTreeMap;
use std::path::Path;

use crate::scenario::LinguaFile;
use crate::{Result, artifacts};

pub fn package(directory: &Path) -> Result<Vec<LinguaFile>> {
    fn scan(
        root: &Path,
        directory: &Path,
        files: &mut Vec<LinguaFile>,
        bytes: &mut u64,
        entries: &mut usize,
        depth: usize,
    ) -> Result<()> {
        if depth > 32 {
            return Err("Lingua package exceeds 32 directory levels".into());
        }
        for entry in std::fs::read_dir(directory)? {
            *entries += 1;
            if *entries > 4096 {
                return Err("Lingua package exceeds 4096 directory entries".into());
            }
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err("Lingua packages do not follow symlinks".into());
            }
            if kind.is_dir() {
                scan(root, &entry.path(), files, bytes, entries, depth + 1)?;
            } else if kind.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|value| value == "lingua")
            {
                *bytes = bytes.saturating_add(entry.metadata()?.len());
                if files.len() >= 256 || *bytes > 64 * 1024 * 1024 {
                    return Err("Lingua package exceeds 256 files or 64 MiB".into());
                }
                files.push(LinguaFile {
                    name: entry
                        .path()
                        .strip_prefix(root)?
                        .to_str()
                        .ok_or("Lingua path is not UTF-8")?
                        .into(),
                    file: entry
                        .path()
                        .strip_prefix(root)?
                        .to_str()
                        .ok_or("Lingua path is not UTF-8")?
                        .into(),
                    hash: artifacts::file_hash(&entry.path())?,
                });
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    scan(directory, directory, &mut files, &mut 0, &mut 0, 0)?;
    if files.is_empty() {
        return Err("the seed package contains no .lingua files".into());
    }
    files.sort_by(|left, right| left.file.cmp(&right.file));
    Ok(files)
}

pub(crate) async fn import(
    engine: &engine::Engine,
    files: &[LinguaFile],
    root: &Path,
    working: &Path,
) -> Result<nucleus::simulation::Observation> {
    std::fs::create_dir(working)?;
    let mut authored = BTreeMap::new();
    for (index, source) in files.iter().enumerate() {
        let path = root.join(&source.file);
        let copy = working.join(format!("{index:04}.lingua"));
        std::fs::copy(path, &copy)?;
        if artifacts::file_hash(&copy)? != source.hash {
            return Err("Lingua seed hash does not match".into());
        }
        authored.insert(source.name.clone(), source.hash.clone());
    }
    let imported = engine.import_lingua_directory(working).await?;
    if !imported.conflicts.is_empty() {
        return Err(format!(
            "Lingua seed refused: {}",
            imported
                .conflicts
                .iter()
                .map(|conflict| {
                    let file = Path::new(&conflict.path)
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.parse::<usize>().ok())
                        .and_then(|index| files.get(index));
                    format!(
                        "{}: {}",
                        file.map_or("package", |file| file.name.as_str()),
                        conflict.reason
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        )
        .into());
    }
    run_independent_sources(engine, working).await?;
    Ok(nucleus::simulation::Observation::LinguaImported {
        files: authored,
        created: imported.created,
        updated: imported.updated_from_disk,
    })
}

/// Removes this run's directory from the source addresses the engine remembered for the
/// imported Records. The engine keeps the absolute address of each working copy, which lies
/// inside the run's directory, so a replay importing from another directory reached another
/// state. The address keeps the copy's place in the run:
/// `file:///working/<cell>.lingua/0000.lingua#<uid>`.
async fn run_independent_sources(engine: &engine::Engine, working: &Path) -> Result<()> {
    let folder = working
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Lingua working folder is not UTF-8")?;
    let marker = format!("/working/{folder}/");
    let rows: Vec<(String, String)> = store::sqlx::query_as(
        "SELECT record_uid, uri FROM record_source_location WHERE instr(uri, ?) > 0",
    )
    .bind(&marker)
    .fetch_all(&engine.store.pool)
    .await?;
    for (record, uri) in rows {
        let Some(place) = uri
            .rfind(&marker)
            .and_then(|start| uri.get(start..))
            .filter(|_| uri.starts_with("file:"))
        else {
            continue;
        };
        let canonical = format!("file://{place}");
        if canonical != uri {
            store::sqlx::query(
                "UPDATE OR REPLACE record_source_location SET uri = ?
                 WHERE record_uid = ? AND uri = ?",
            )
            .bind(&canonical)
            .bind(&record)
            .bind(&uri)
            .execute(&engine.store.pool)
            .await?;
        }
    }
    Ok(())
}
