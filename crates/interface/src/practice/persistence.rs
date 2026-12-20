//! Retained Instinct examples: a private Cell and a manifest per example, laid out as earlier
//! Lince releases kept them, so an example kept then still opens.
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use rustix::fs::{AtFlags, CWD, Mode, OFlags, mkdirat, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};

const LIMIT: u64 = 1 << 20;
const MANIFEST: &str = "retained.json";
const ROOT: &str = "instinct-practice";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub source: String,
    pub records: Vec<String>,
}

impl Manifest {
    fn check(&self, source: &str) -> io::Result<()> {
        if self.source == source
            && nucleus::valid_uid(source, "g")
            && self.records.iter().all(|r| nucleus::valid_uid(r, "r"))
        {
            Ok(())
        } else {
            Err(io::Error::other(
                "Retained practice identities do not match their directory",
            ))
        }
    }
}

#[derive(Debug)]
pub struct Directory {
    pub path: PathBuf,
    pub(super) fd: File,
}

fn flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

impl Directory {
    pub fn open(base: &Path, source: &str, create: bool) -> io::Result<Self> {
        if !nucleus::valid_uid(source, "g") {
            return Err(io::Error::other("Invalid practice source"));
        }
        let parent = openat(CWD, base, flags(), Mode::empty())?;
        if create {
            match mkdirat(&parent, ROOT, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(e) => return Err(e.into()),
            }
        }
        let root = openat(&parent, ROOT, flags(), Mode::empty())?;
        if create {
            mkdirat(&root, source, Mode::RWXU)?;
        }
        let fd = openat(&root, source, flags(), Mode::empty())?.into();
        Ok(Self {
            path: base.join(ROOT).join(source),
            fd,
        })
    }

    pub fn read(&self, source: &str) -> io::Result<Manifest> {
        let file = File::from(openat(
            &self.fd,
            MANIFEST,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        if !file.metadata()?.is_file() {
            return Err(io::Error::other(
                "The practice manifest must be an ordinary file",
            ));
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("Practice metadata exceeds 1 MiB"));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        manifest.check(source)?;
        Ok(manifest)
    }

    pub fn keep(&self, manifest: &Manifest) -> io::Result<()> {
        manifest.check(self.path.file_name().and_then(|n| n.to_str()).unwrap_or(""))?;
        let bytes = serde_json::to_vec(manifest)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("Practice metadata exceeds 1 MiB"));
        }
        let temp = format!(".retained-{}.tmp", lince_scene::Pid::generate());
        let mut file = File::from(openat(
            &self.fd,
            temp.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            renameat(&self.fd, temp.as_str(), &self.fd, MANIFEST)?;
            self.fd.sync_all()
        })();
        if result.is_err() {
            let _ = unlinkat(&self.fd, temp.as_str(), AtFlags::empty());
        }
        result
    }

    fn ordinary(&self, name: &str, optional: bool) -> io::Result<bool> {
        match fs::symlink_metadata(self.path.join(name)) {
            Ok(m) if m.is_file() => Ok(true),
            Ok(_) => Err(io::Error::other(format!(
                "Practice {name} must be an ordinary file"
            ))),
            Err(e) if optional && e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn discard(self) -> io::Result<()> {
        let found = fs::symlink_metadata(&self.path)?;
        let held = self.fd.metadata()?;
        if !found.is_dir() || (found.dev(), found.ino()) != (held.dev(), held.ino()) {
            return Err(io::Error::other("The practice directory was replaced"));
        }
        fs::remove_dir_all(self.path)
    }
}

/// Only kept directories are opened. Interrupted setups and unrecognised entries are preserved.
pub fn retained(base: &Path) -> io::Result<Vec<String>> {
    let root = base.join(ROOT);
    match fs::symlink_metadata(&root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
        Ok(m) if !m.is_dir() => {
            return Err(io::Error::other(
                "Practice storage must be an ordinary directory",
            ));
        }
        Ok(_) => (),
    }
    let mut sources = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(source) = entry.file_name().to_str()
            && nucleus::valid_uid(source, "g")
            && fs::symlink_metadata(entry.path().join(MANIFEST)).is_ok()
        {
            sources.push(source.to_owned());
        }
    }
    Ok(sources)
}

pub async fn open_cell(
    dir: &Directory,
    restore: bool,
    assistant: bool,
) -> Result<cell::CellRuntime, String> {
    let err = |e: io::Error| e.to_string();
    for name in [
        "cell.db",
        "cell.db-wal",
        "cell.db-shm",
        "cell.db-journal",
        "sealing.json",
    ] {
        dir.ordinary(name, !restore || name != "cell.db")
            .map_err(err)?;
    }
    let key = dir.ordinary("root.key", true).map_err(err)?;
    let db = dir.path.join("cell.db");
    let engine = engine::Engine::open(&format!("sqlite://{}", db.display()))
        .await
        .map_err(|e| e.to_string())?;
    engine
        .set_command_directory(&dir.path)
        .map_err(|e| e.to_string())?;
    engine
        .install_karma_runtime_config(
            engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host(
                "instinct-practice".into(),
            )
            .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    engine.set_root_key_path(dir.path.join("root.key"));
    engine.set_sealing_keyring_path(dir.path.join("sealing.json"));
    if key
        && let Some(organ) = store::organs::local(&engine.store.pool)
            .await
            .map_err(|e| e.to_string())?
    {
        let signer = engine
            .operational_key_for(&organ.uid)
            .await
            .map_err(|e| e.to_string())?;
        engine
            .set_signer(signer.clone())
            .await
            .map_err(|e| e.to_string())?;
        engine
            .set_organ_signer(signer)
            .await
            .map_err(|e| e.to_string())?;
    }
    let engine = Arc::new(engine);
    let saved_fiote = match openat(&dir.fd, "fiote", flags(), Mode::empty()) {
        Ok(_) => true,
        Err(rustix::io::Errno::NOENT) => false,
        Err(e) => return Err(e.to_string()),
    };
    let fiote = if assistant || (restore && saved_fiote) {
        Some(Arc::new(
            cell::fiote::Host::open(engine.clone(), dir.path.join("fiote")).await?,
        ))
    } else {
        None
    };
    Ok(cell::CellRuntime {
        commands: cell::terminal::commands::CommandHost::new(dir.path.join("commands")),
        store: engine.store.clone(),
        engine,
        lanes: Arc::new(cell::LaneHub::new()),
        wire: Default::default(),
        fiote,
        speech: None,
        information: None,
    })
}

pub async fn close_cell(runtime: cell::CellRuntime) {
    runtime.commands.shutdown().await;
    if let Some(wire) = runtime.wire.write().await.take() {
        wire.endpoint().close().await;
    }
    if let Some(fiote) = runtime.fiote {
        fiote.stop_all().await;
    }
    runtime.store.pool.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fiote_lesson_keeps_its_proposal_without_a_provider() {
        use cell::{FioteRequest, FioteService};
        let root = tempfile::tempdir().unwrap();
        let directory = Directory::open(root.path(), &nucleus::new_uid("g"), true).unwrap();
        let sample = open_cell(&directory, false, true).await.unwrap();
        let records = crate::practice_fixture::prepare(&sample, &directory.path, "learn-fiote")
            .await
            .unwrap();
        close_cell(sample).await;

        let sample = open_cell(&directory, true, false).await.unwrap();
        let host = sample.fiote.as_ref().unwrap();
        let status = host
            .handle(FioteRequest::InspectThread {
                thread: records[0].clone(),
            })
            .await
            .unwrap();
        assert!(!status.has_key && status.running.is_empty() && !status.login_pending);
        assert!(!status.providers.is_empty());
        let message = ::store::records::get(&sample.store.pool, &records[1])
            .await
            .unwrap()
            .unwrap();
        assert!(message.body.contains("Nothing has changed yet"));
        let meta =
            ::store::records::get_extension(&sample.store.pool, &records[1], "lince.message")
                .await
                .unwrap()
                .unwrap();
        assert_eq!(meta["author"], status.record);
        close_cell(sample).await;
    }

    #[test]
    fn retained_identity_and_removal_stay_in_the_original_sample() {
        let root = tempfile::tempdir().unwrap();
        let source = nucleus::new_uid("g");
        let directory = Directory::open(root.path(), &source, true).unwrap();
        let sample = Manifest {
            source: source.clone(),
            records: vec![nucleus::new_uid("r")],
        };
        directory.keep(&sample).unwrap();
        assert_eq!(retained(root.path()).unwrap(), [source.clone()]);
        assert_eq!(directory.read(&source).unwrap().records, sample.records);
        assert!(directory.read(&nucleus::new_uid("g")).is_err());
        let moved = directory.path.with_extension("moved");
        fs::rename(&directory.path, &moved).unwrap();
        std::os::unix::fs::symlink(root.path(), &directory.path).unwrap();
        assert!(directory.discard().is_err());
        assert!(moved.join(MANIFEST).is_file());
    }
}
