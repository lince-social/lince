//! Prepare independent files under the exclusive branch lease. No commit
//! decision, authority callback, or change to the live HEAD runs on a helper.
use super::*;
use std::path::PathBuf;
use std::thread;

// Bound both the number of open scratch files and the number of helpers.
// The previous single-file writer also used "writing".
pub(super) const SCRATCH: [&str; 3] = ["writing", "writing-1", "writing-2"];

// A later sync of the branch itself cannot publish its own name. Make
// newly created components reachable before the first decision can succeed.
pub(super) fn provision(dir: &Path) -> io::Result<()> {
    if dir.try_exists()? {
        return Ok(());
    }
    #[cfg(unix)]
    let parents = {
        let mut parents = Vec::new();
        for ancestor in dir.ancestors().skip(1) {
            let parent = if ancestor.as_os_str().is_empty() {
                Path::new(".")
            } else {
                ancestor
            };
            parents.push(parent);
            if parent.try_exists()? {
                break;
            }
        }
        parents
    };
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    for parent in parents {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

struct Staged {
    file: File,
    temporary: PathBuf,
    destination: PathBuf,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.temporary.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

fn seal(group: &[(Phase, Option<Staged>)]) -> io::Result<()> {
    let mut files = group.iter().filter_map(|(_, entry)| entry.as_ref());
    let Some(first) = files.next() else {
        return Ok(());
    };
    thread::scope(|scope| {
        let mut jobs = Vec::new();
        for entry in files {
            match thread::Builder::new().spawn_scoped(scope, move || entry.file.sync_all()) {
                Ok(job) => jobs.push(job),
                // Constrained workers may disallow new threads. They must
                // still complete every barrier before any rename.
                Err(_) => entry.file.sync_all()?,
            }
        }
        let result = first.file.sync_all();
        for job in jobs {
            job.join()
                .map_err(|_| io::Error::other("branch file sync failed"))??;
        }
        result
    })
}

impl Branch<'_> {
    pub(super) fn prepare_files(
        &self,
        root: Digest,
        bytes: &[u8],
        manifest: &Manifest,
        change: &Proposal,
        at: &mut impl FnMut(Phase) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut entries = vec![(Phase::Intent, Some(root), bytes)];
        for (kind, data) in &change.products {
            entries.push((
                Phase::Stored(*kind),
                Some(manifest.products[kind]),
                data.as_slice(),
            ));
        }
        entries.push((Phase::Prepared, None, root.as_slice()));

        for batch in entries.chunks(SCRATCH.len()) {
            let mut group: Vec<(Phase, Option<Staged>)> = Vec::with_capacity(batch.len());
            for &(phase, key, data) in batch {
                let destination = match key {
                    Some(hash) => {
                        let path = self.dir.join(blake3::Hash::from_bytes(hash).to_string());
                        if path.try_exists().map_err(io_error)? {
                            self.blob(hash, data.len())?;
                            group.push((phase, None));
                            continue;
                        }
                        if group
                            .iter()
                            .any(|(_, f)| f.as_ref().is_some_and(|s| s.destination == path))
                        {
                            group.push((phase, None));
                            continue;
                        }
                        path
                    }
                    None => self.dir.join("prepared-head"),
                };
                let temporary = self.dir.join(SCRATCH[group.len()]);
                let mut entry = Staged {
                    file: File::create_new(&temporary).map_err(io_error)?,
                    temporary,
                    destination,
                };
                entry.file.write_all(data).map_err(io_error)?;
                group.push((phase, Some(entry)));
            }
            seal(&group).map_err(io_error)?;
            for (phase, entry) in group {
                if let Some(mut entry) = entry {
                    fs::rename(&entry.temporary, &entry.destination).map_err(io_error)?;
                    entry.temporary.clear();
                }
                if phase != Phase::Prepared {
                    at(phase)?;
                }
            }
        }
        self.sync()?;
        at(Phase::Prepared)
    }
}
