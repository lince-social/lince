//! A repeated preview still runs the worker and rechecks the branch and grants.
//! Only skip replacing a private file this Cell already made durable. Never
//! retain the input, reply, file handle or any authority to keep the trial.
use super::{Digest, Mutex, Pages, Trial, archive, error};
use std::{
    fs::{self, File, Metadata},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const RECENT: usize = 32;

#[derive(PartialEq)]
struct Identity(u64, u64, u64, i64, i64);

fn identity(m: Metadata) -> Result<Identity, String> {
    if !m.is_file() || m.nlink() != 1 || m.mode() & 0o077 != 0 || m.len() > archive::MAX_BYTES {
        return Err("Expected a bounded private site candidate".into());
    }
    Ok(Identity(
        m.dev(),
        m.ino(),
        m.len(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}

pub(super) struct Stamp {
    actor: Digest,
    candidate: String,
    file: Identity,
}

// Compare the same encoding archive::write_file writes, without keeping a
// second copy of a potentially large world or decoding an untrusted file.
struct Compare<R>(R);

impl<R: BufRead> Write for Compare<R> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let current = self.0.fill_buf()?;
        let n = current.len().min(bytes.len());
        if (n == 0 && !bytes.is_empty()) || current[..n] != bytes[..n] {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.0.consume(n);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn unchanged(path: &Path, expected: &Identity, trial: &Trial) -> Result<bool, String> {
    use rustix::fs::OFlags;
    let file = File::options()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(error)?;
    if identity(file.metadata().map_err(error)?)? != *expected {
        return Ok(false);
    }
    let mut comparison = Compare(BufReader::new((&file).take(archive::MAX_BYTES + 1)));
    Ok(serde_json::to_writer(&mut comparison, trial).is_ok()
        && comparison.0.fill_buf().map_err(error)?.is_empty()
        && identity(file.metadata().map_err(error)?)? == *expected
        && identity(fs::symlink_metadata(path).map_err(error)?)? == *expected)
}

pub(super) fn persist(
    pages: &Mutex<Pages>,
    path: &Path,
    actor: Digest,
    candidate: &str,
    trial: &Trial,
) -> Result<(), String> {
    // Take the stamp out before checking. No file I/O under the page lock,
    // and a failed write (including a failed directory sync) leaves no hit.
    let prior = {
        let mut pages = pages.lock().map_err(error)?;
        let recent = &mut pages.persisted;
        let index = recent
            .iter()
            .position(|p| p.actor == actor && p.candidate == candidate);
        index.and_then(|index| recent.remove(index))
    };
    if let Some(parent) = path.parent()
        && let Ok(m) = fs::symlink_metadata(parent)
        && !m.is_dir()
    {
        return Err("Expected the private artifact directory".into());
    }
    let existing = match fs::symlink_metadata(path) {
        Ok(m) => Some(identity(m)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(error(e)),
    };
    let stamp = if let Some(prior) = prior
        && existing.as_ref() == Some(&prior.file)
        && unchanged(path, &prior.file, trial)?
    {
        prior
    } else {
        let synced = archive::write_file(path, trial)?;
        let file = identity(synced.metadata().map_err(error)?)?;
        if identity(fs::symlink_metadata(path).map_err(error)?)? != file {
            return Err("Site candidate changed during publication".into());
        }
        Stamp {
            actor,
            candidate: candidate.to_owned(),
            file,
        }
    };
    let mut pages = pages.lock().map_err(error)?;
    pages
        .persisted
        .retain(|p| p.actor != actor || p.candidate != candidate);
    if pages.persisted.len() == RECENT {
        pages.persisted.pop_front();
    }
    pages.persisted.push_back(stamp);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::project;
    use super::*;
    use std::os::unix::fs::symlink;

    fn trial() -> Trial {
        let input = project::Request::new(
            project::World::empty("studio", "east north up", 1),
            vec![project::Operation::Audit],
        );
        let reply = project::execute(input.clone(), || false).unwrap();
        Trial {
            parent: None,
            branch: "studio".into(),
            input,
            reply,
        }
    }

    #[test]
    fn only_the_same_durable_private_candidate_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let trial = trial();
        let bytes = serde_json::to_vec(&trial).unwrap();
        let id = archive::digest(&trial).unwrap();
        let path = dir.path().join(&id);
        let pages = Mutex::new(Pages::default());
        let save = |actor| persist(&pages, &path, actor, &id, &trial).unwrap();
        let inode = || fs::symlink_metadata(&path).unwrap().ino();
        save([1; 32]);
        let original = File::open(&path).unwrap();
        save([1; 32]);
        assert_eq!(original.metadata().unwrap().ino(), inode());
        assert_eq!(pages.lock().unwrap().persisted.len(), 1);

        // Matching bytes alone cannot prove a successful file and directory sync.
        let tmp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        fs::write(tmp.path(), &bytes).unwrap();
        let unverified = tmp.persist(&path).unwrap();
        save([1; 32]);
        assert_ne!(unverified.metadata().unwrap().ino(), inode());
        let first_actor = File::open(&path).unwrap();
        save([2; 32]);
        assert_ne!(first_actor.metadata().unwrap().ino(), inode());

        let mut corrupt = bytes.clone();
        corrupt[0] ^= 1;
        let mut longer = bytes.clone();
        longer.push(b' ');
        for invalid in [&corrupt[..], &longer[..], &bytes[..bytes.len() - 1]] {
            fs::write(&path, invalid).unwrap();
            // Even if metadata matched, the entire byte stream must agree.
            let stamp = identity(fs::symlink_metadata(&path).unwrap()).unwrap();
            assert!(!unchanged(&path, &stamp, &trial).unwrap());
            save([2; 32]);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        save([2; 32]);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn unsafe_candidate_paths_invalidate_prior_success() {
        let dir = tempfile::tempdir().unwrap();
        let trial = trial();
        let id = archive::digest(&trial).unwrap();
        let path = dir.path().join(&id);
        let pages = Mutex::new(Pages::default());
        let save = || persist(&pages, &path, [1; 32], &id, &trial);
        save().unwrap();
        let target = dir.path().join("target");
        fs::rename(&path, &target).unwrap();
        symlink(&target, &path).unwrap();
        assert!(save().is_err());
        assert!(pages.lock().unwrap().persisted.is_empty());
        assert_eq!(
            fs::read(&target).unwrap(),
            serde_json::to_vec(&trial).unwrap()
        );
        fs::remove_file(&path).unwrap();
        fs::hard_link(&target, &path).unwrap();
        assert!(save().is_err());
        fs::remove_file(&target).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(archive::MAX_BYTES + 1)
            .unwrap();
        assert!(save().is_err());
    }
}
