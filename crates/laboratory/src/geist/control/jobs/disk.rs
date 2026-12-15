//! Immutable source data, two generations of checkpoints and small progress
//! events. The only visible decision is replacement of the head. A crash
//! before that point leaves an unreferenced checkpoint, never a partial one.
use super::{
    Digest, Lifetime, Method, Project, Queue, Status, Value, forecast::journal::Recording, json, ppo,
};
use crate::geist::{
    control::{model::Model, project::Session},
    digest, encode, fingerprint,
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{BufWriter, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const LIMIT: usize = 64 << 20;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Head {
    version: u8,
    pub id: String,
    pub lifetime: Lifetime,
    pub status: Status,
    pub cursor: u64,
    pub source: Digest,
    observations: Option<Digest>,
    pub method: String,
    pub flight: bool,
    pub best_validation: Option<f64>,
    pub epoch: u32,
    pub epochs: u32,
    pub checkpoint: Option<Digest>,
    previous: Option<Digest>,
    parent: Option<(String, u64)>,
    event: Value,
}

impl Head {
    /// Prevent identical jobs sharing a provider's idempotency key. The
    /// provider never receives a direct checksum of a withheld dataset.
    pub fn service_id(&self) -> Result<Digest, String> {
        fingerprint(&("geist/training/1", &self.id, self.source), 1024).map(|p| p.0)
    }

    pub fn summary(&self) -> Result<Value, String> {
        serde_json::to_value(self).map_err(err)
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Progress {
    model: Option<Model>,
    notes: String,
    session: Option<Session>,
    ppo: Option<ppo::Checkpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settling: Option<super::super::train::settle::Checkpoint>,
    latent: Option<super::super::train::latent::Checkpoint>,
    sequence: Option<super::super::train::Checkpoint>,
    provider: Option<super::super::service::Continuation>,
}

pub(super) struct Run {
    pub head: Head,
    pub project: Project,
    pub method: Method,
    pub ppo: Option<ppo::Checkpoint>,
    pub settling: Option<super::super::train::settle::Checkpoint>,
    pub latent: Option<super::super::train::latent::Checkpoint>,
    pub sequence: Option<super::super::train::Checkpoint>,
    pub provider: Option<super::super::service::Continuation>,
}

pub(super) struct Job {
    pub dir: PathBuf,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn new_id() -> Result<String, String> {
    let mut random = [0; 32];
    let count = rustix::rand::getrandom(&mut random[..], rustix::rand::GetRandomFlags::NONBLOCK)
        .map_err(err)?;
    if count != random.len() {
        return Err("Could not allocate a training identity".into());
    }
    Ok(blake3::Hash::from_bytes(random).to_string())
}

pub(super) fn private_dir(dir: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(err)?;
    if !fs::symlink_metadata(dir).map_err(err)?.is_dir() {
        return Err("Training data needs a private directory".into());
    }
    Ok(())
}

fn sync(dir: &Path) -> Result<(), String> {
    File::open(dir).and_then(|f| f.sync_all()).map_err(err)
}

fn read(file: File, limit: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(err)?;
    if data.len() > limit {
        return Err("Training object exceeds limit".into());
    }
    Ok(data)
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    file.write_all(bytes).map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    file.persist(dir.join(name)).map_err(err)?;
    sync(dir)
}

fn pack(value: &impl Serialize) -> Result<Vec<u8>, String> {
    fingerprint(value, 160 << 20)?;
    let mut writer =
        BufWriter::with_capacity(64 << 10, ZlibEncoder::new(Vec::new(), Compression::fast()));
    serde_json::to_writer(&mut writer, value).map_err(err)?;
    let data = writer.into_inner().map_err(err)?.finish().map_err(err)?;
    if data.len() > LIMIT {
        return Err("Training checkpoint exceeds 64 MiB compressed".into());
    }
    Ok(data)
}

fn unpack<T: serde::de::DeserializeOwned>(file: File, hash: Digest) -> Result<T, String> {
    let data = read(file, LIMIT)?;
    if digest(&data) != hash {
        return Err("Changed training source or checkpoint".into());
    }
    let mut decoded = Vec::new();
    ZlibDecoder::new(&data[..])
        .take((160 << 20) + 1)
        .read_to_end(&mut decoded)
        .map_err(err)?;
    if decoded.len() > 160 << 20 {
        return Err("Oversized training payload".into());
    }
    serde_json::from_slice(&decoded).map_err(err)
}

impl Queue {
    /// A local optimizer continuation has no provider cursor or job-specific
    /// capability. Hard-link only immutable objects on this private volume.
    /// Advancing or deleting either branch leaves the other independent.
    pub(super) fn branch(&self, parent: &Job, mut head: Head) -> Result<Value, String> {
        let id = new_id()?;
        let checkpoint = head.checkpoint.ok_or("No committed block to fork")?;
        let init = tempfile::Builder::new()
            .prefix("fork-")
            .tempdir_in(&self.root)
            .map_err(err)?;
        let branch = Job {
            dir: init.path().to_owned(),
        };
        {
            let _lease = parent.lock()?;
            if parent.head()?.cursor != head.cursor {
                return Err(
                    "Training advanced while forking. Inspect and select the new boundary".into(),
                );
            }
            let link = |name: &str| {
                fs::hard_link(parent.dir.join(name), branch.dir.join(name)).map_err(err)
            };
            link("source")?;
            link(&object(checkpoint))?;
            if head.observations.is_some() {
                link("observations")?;
            }
        }
        head.parent = Some((head.id, head.cursor));
        head.id = id.clone();
        head.previous = None;
        head.cursor = 0;
        let summary = branch.publish(
            &mut head,
            Status::Paused,
            "Forked a committed training block",
            Value::Null,
        )?;
        fs::rename(init.path(), self.root.join(id)).map_err(err)?;
        sync(&self.root)?;
        Ok(summary)
    }

    pub(super) fn job(&self, id: &str) -> Result<Job, String> {
        if !valid_id(id) {
            return Err("Invalid training job ID".into());
        }
        let dir = self.root.join(id);
        if !fs::symlink_metadata(&dir).map_err(err)?.is_dir() {
            return Err("Invalid training job directory".into());
        }
        Ok(Job { dir })
    }

    pub(super) fn list(&self) -> Result<Value, String> {
        let mut result = vec![];
        for entry in fs::read_dir(&self.root).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            let Some(id) = name.to_str().filter(|id| valid_id(id)) else {
                continue;
            };
            result.push(self.job(id)?.head()?);
            if result.len() > 4096 {
                return Err("Archive inactive training jobs before listing".into());
            }
        }
        result.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        serde_json::to_value(result).map_err(err)
    }

    pub(super) fn create(
        &self,
        mut project: Project,
        method: Method,
        lifetime: Lifetime,
        parent: Option<(String, u64)>,
        recording: Option<&Recording>,
    ) -> Result<Value, String> {
        let id = new_id()?;
        project.validate_session()?;
        method.prepare(&mut project)?;
        let init = tempfile::Builder::new()
            .prefix("new-")
            .tempdir_in(&self.root)
            .map_err(err)?;
        let job = Job {
            dir: init.path().to_owned(),
        };
        let observations = if let Some(recording) = recording {
            let bytes = pack(recording)?;
            write(&job.dir, "observations", &bytes)?;
            Some(digest(&bytes))
        } else {
            None
        };
        let data = pack(&(&project, &method, observations))?;
        let source = digest(&data);
        let head = Head {
            version: 1,
            id: id.clone(),
            lifetime,
            status: Status::Draft,
            cursor: 0,
            source,
            observations,
            flight: false,
            best_validation: None,
            method: method.name().into(),
            epoch: 0,
            epochs: project.config.epochs,
            checkpoint: None,
            previous: None,
            parent,
            event: Value::Null,
        };
        let mut run = Run {
            head,
            project,
            method,
            ppo: None,
            settling: None,
            latent: None,
            sequence: None,
            provider: None,
        };
        let estimate = run.estimate()?;
        write(&job.dir, "source", &data)?;
        let result = job.publish(&mut run.head, Status::Draft, "Created", estimate)?;
        fs::rename(init.path(), self.root.join(id)).map_err(err)?;
        sync(&self.root)?;
        Ok(result)
    }
}

impl Job {
    fn open(&self, name: &str) -> Result<File, String> {
        File::open(self.dir.join(name)).map_err(err)
    }

    pub fn data(&self, head: &Head) -> Result<Option<Recording>, String> {
        head.observations
            .map(|hash| unpack(self.open("observations")?, hash))
            .transpose()
    }

    pub fn head(&self) -> Result<Head, String> {
        let data = read(self.open("head")?, 64 << 10)?;
        let (seal, head): (Digest, Head) = serde_json::from_slice(&data).map_err(err)?;
        if head.version != 1
            || head.cursor == 0
            || head.epoch > head.epochs
            || (head.epoch > 0) != head.checkpoint.is_some()
            || (head.status == Status::Completed) != (head.epoch == head.epochs)
            || (head.flight && head.status != Status::Running)
            || self.dir.file_name().and_then(|s| s.to_str()) != Some(head.id.as_str())
            || digest(&encode(&head)?) != seal
        {
            return Err("Changed training metadata or job ID".into());
        }
        Ok(head)
    }

    pub fn lock(&self) -> Result<File, String> {
        let f = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.dir.join("lock"))
            .map_err(err)?;
        f.lock().map_err(err)?;
        Ok(f)
    }

    pub fn runner(&self) -> Result<File, String> {
        let f = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.dir.join("worker"))
            .map_err(err)?;
        f.try_lock()
            .map_err(|_| "A training block is already in flight")?;
        Ok(f)
    }

    pub fn read(&self) -> Result<Run, String> {
        // Pin the checkpoint file while the head is stable. Source data is
        // immutable and shared across every generation.
        let (head, source, checkpoint) = {
            let _lease = self.lock()?;
            let head = self.head()?;
            let source = self.open("source")?;
            let checkpoint = head
                .checkpoint
                .map(|hash| self.open(&object(hash)).map(|file| (file, hash)))
                .transpose()?;
            (head, source, checkpoint)
        };
        let (mut project, method, observations): (Project, Method, Option<Digest>) =
            unpack(source, head.source)?;
        if observations != head.observations
            || head.method != method.name()
            || head.epochs != project.config.epochs
        {
            return Err("Changed source metadata".into());
        }
        let run = if let Some((file, hash)) = checkpoint {
            let progress: Progress = unpack(file, hash)?;
            project.model = progress.model;
            project.notes = progress.notes;
            project.session = progress.session;
            Run {
                head,
                method,
                project,
                ppo: progress.ppo,
                settling: progress.settling,
                latent: progress.latent,
                sequence: progress.sequence,
                provider: progress.provider,
            }
        } else {
            Run {
                head,
                method,
                project,
                ppo: None,
                settling: None,
                latent: None,
                sequence: None,
                provider: None,
            }
        };
        run.validate()?;
        Ok(run)
    }

    pub fn publish(
        &self,
        head: &mut Head,
        status: Status,
        message: &str,
        metrics: Value,
    ) -> Result<Value, String> {
        head.cursor = head
            .cursor
            .checked_add(1)
            .ok_or("Training cursor overflow")?;
        head.status = status;
        if status != Status::Running {
            head.flight = false;
        }
        head.event = json!({
            "cursor": head.cursor, "epoch":head.epoch, "status":status,
            "message":message.chars().take(1024).collect::<String>(), "metrics":metrics,
        });
        let event = encode(&head.event)?;
        let data = encode(&(digest(&encode(&head)?), &head))?;
        if data.len() > 64 << 10 || event.len() > 32 << 10 {
            return Err("Oversized training event".into());
        }
        write(&self.dir, &format!("event-{}", head.cursor), &event)?;
        write(&self.dir, "head", &data)?;
        head.summary()
    }

    pub fn events(&self, after: u64) -> Result<Value, String> {
        let head = self.head()?;
        if after > head.cursor {
            return Err("Event cursor belongs to another revision".into());
        }
        let mut out = head.summary()?;
        let end = after.saturating_add(256).min(head.cursor);
        let mut events: Vec<Value> = Vec::new();
        for cursor in after.saturating_add(1)..=end {
            let data = read(self.open(&format!("event-{cursor}"))?, 32 << 10)?;
            let event: Value = serde_json::from_slice(&data).map_err(err)?;
            if event["cursor"] != cursor {
                return Err("Invalid training event ordering".into());
            }
            events.push(event);
        }
        out["pool"] = json!(crate::geist::worker::admission::pressure());
        out["events"] = Value::Array(events);
        out["next"] = json!(end);
        Ok(out)
    }

    pub fn checkpoint(
        &self,
        run: &mut Run,
        complete: bool,
        mut metrics: Value,
    ) -> Result<Value, String> {
        run.validate()?;
        let data = pack(&Progress {
            model: run.project.model.take(),
            notes: std::mem::take(&mut run.project.notes),
            session: run.project.session.take(),
            ppo: run.ppo.take(),
            settling: run.settling.take(),
            latent: run.latent.take(),
            sequence: run.sequence.take(),
            provider: run.provider.take(),
        })?;
        let checkpoint = digest(&data);
        metrics["checkpoint_bytes"] = json!(data.len());
        let _lease = self.lock()?;
        let current = self.head()?;
        if current.cursor != run.head.cursor || current.status != Status::Running {
            return current.summary();
        }
        write(&self.dir, &object(checkpoint), &data)?;
        let stale = run.head.previous;
        run.head.previous = run.head.checkpoint;
        run.head.checkpoint = Some(checkpoint);
        run.head.flight = false;
        let status = if complete {
            Status::Completed
        } else {
            Status::Running
        };
        let result = self.publish(
            &mut run.head,
            status,
            if complete { "Completed" } else { "Checkpoint" },
            metrics,
        )?;
        if let Some(id) = stale
            && id != checkpoint
            && Some(id) != run.head.previous
        {
            let _ = fs::remove_file(self.dir.join(object(id)));
        }
        Ok(result)
    }

    pub fn delete(&self) -> Result<Value, String> {
        let _runner = self.runner()?;
        let _lease = self.lock()?;
        let head = self.head()?;
        if matches!(head.status, Status::Running | Status::Queued) {
            return Err("Stop the active training job before deleting it".into());
        }
        let root = self.dir.parent().ok_or("Missing job directory")?;
        let trash = root.join(format!("deleted-{}", head.id));
        fs::rename(&self.dir, &trash).map_err(err)?;
        sync(root)?;
        fs::remove_dir_all(trash).map_err(err)?;
        Ok(json!({"id":head.id,"deleted":true}))
    }
}

fn object(hash: Digest) -> String {
    format!("checkpoint-{}", blake3::Hash::from_bytes(hash))
}
