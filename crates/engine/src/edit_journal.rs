use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc as tasks, oneshot};

use crate::{
    Engine, EngineError,
    actions::{Action, ActionOutcome},
    record_change::Request,
};

const FILE: &str = "edits.journal";
const MARKER: u8 = 0xed;
const HEADER: usize = 1 + 4 + 8;
const GATHER: Duration = Duration::from_millis(2);
const GATHER_BYTES: usize = 64 * 1024;
const EMPTY_AFTER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub request: Request,
}

pub type Applied = Result<ActionOutcome, (String, Option<String>)>;

#[derive(Clone)]
pub struct EditJournal {
    shared: Arc<Shared>,
}

struct Shared {
    path: PathBuf,
    writer: Mutex<Option<mpsc::Sender<Append>>>,
    worker: Mutex<Option<thread::JoinHandle<()>>> ,
    pending: Arc<AtomicU64>,
    #[cfg(feature = "measure")]
    stats: Arc<Stats>,
}

#[cfg(feature = "measure")]
#[derive(Debug, Default)]
pub struct Stats {
    pub appended: AtomicU64,
    pub flushes: AtomicU64,
    pub applied: AtomicU64,
    pub emptied: AtomicU64,
}

#[cfg(not(feature = "measure"))]
#[derive(Debug, Default)]
pub struct Stats {}

impl Stats {
    #[inline(always)]
    fn emptied(&self) {
        #[cfg(feature = "measure")]
        self.emptied.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    fn flushed(&self) {
        #[cfg(feature = "measure")]
        self.flushes.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    fn appended(&self, _count: u64) {
        #[cfg(feature = "measure")]
        self.appended.fetch_add(_count, Ordering::Relaxed);
    }

    #[inline(always)]
    fn applied(&self) {
        #[cfg(feature = "measure")]
        self.applied.fetch_add(1, Ordering::Relaxed);
    }
}

struct Append {
    frame: Vec<u8>,
    entry: Entry,
    saved: oneshot::Sender<io::Result<()>>,
    applied: oneshot::Sender<Applied>,
}

struct Job {
    entry: Entry,
    applied: Option<oneshot::Sender<Applied>>,
}

impl std::fmt::Debug for EditJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditJournal")
            .field("path", &self.shared.path)
            .field("pending", &self.shared.pending.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl EditJournal {
    pub async fn stop(&self) {
        self.shared.writer.lock().unwrap_or_else(|e|e.into_inner()).take();
        let worker = self.shared.worker.lock().unwrap_or_else(|e|e.into_inner()).take();
        if let Some(worker) = worker {
            let _ = tokio::task::spawn_blocking(move || worker.join()).await;
        }
    }

    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    pub fn pending(&self) -> u64 {
        self.shared.pending.load(Ordering::Acquire)
    }

    #[cfg(feature = "measure")]
    pub fn stats(&self) -> &Stats {
        &self.shared.stats
    }

    pub async fn append(&self, entry: Entry) -> Result<oneshot::Receiver<Applied>, EngineError> {
        let frame = frame(&entry)?;
        let (saved, written) = oneshot::channel();
        let (applied, result) = oneshot::channel();
        self.shared.pending.fetch_add(1, Ordering::AcqRel);
        let sent = self
            .shared
            .writer
            .lock()
            .map_err(|_| stopped())?
            .as_ref().ok_or_else(|| { self.shared.pending.fetch_sub(1, Ordering::AcqRel); stopped() })?
            .send(Append {
                frame,
                entry,
                saved,
                applied,
            });
        if sent.is_err() {
            self.shared.pending.fetch_sub(1, Ordering::AcqRel);
            return Err(stopped());
        }
        match written.await {
            Ok(Ok(())) => Ok(result),
            Ok(Err(error)) => Err(EngineError::Consequence(format!(
                "The edit could not be saved: {error}"
            ))),
            Err(_) => Err(stopped()),
        }
    }
}

fn stopped() -> EngineError {
    EngineError::Consequence("The edit journal has stopped".into())
}

pub fn frame(entry: &Entry) -> Result<Vec<u8>, EngineError> {
    let payload = serde_json::to_vec(entry).map_err(EngineError::Json)?;
    if payload.len() > MAX_ENTRY_BYTES {
        return Err(EngineError::Consequence("The edit is too large".into()));
    }
    let mut frame = Vec::with_capacity(HEADER + payload.len());
    frame.push(MARKER);
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&Sha256::digest(&payload)[..8]);
    frame.extend_from_slice(&payload);
    Ok(frame)
}

pub const FILE_NAME: &str = FILE;

pub fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(mut file) => {
            file.read_to_end(&mut bytes)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    }
    let mut entries = Vec::new();
    let mut at = 0;
    while let Some(header) = bytes.get(at..at + HEADER) {
        let length = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
        let Some(payload) = bytes.get(at + HEADER..at + HEADER + length) else {
            break;
        };
        if header[0] != MARKER
            || length > MAX_ENTRY_BYTES
            || Sha256::digest(payload)[..8] != header[5..HEADER]
        {
            break;
        }
        let Ok(entry) = serde_json::from_slice(payload) else {
            break;
        };
        entries.push(entry);
        at += HEADER + length;
    }
    Ok(entries)
}

impl Engine {
    pub async fn open_edit_journal(
        self: &Arc<Self>,
        directory: &Path,
    ) -> Result<usize, EngineError> {
        std::fs::create_dir_all(directory).map_err(io_error)?;
        let path = directory.join(FILE);
        let replay = read(&path).map_err(io_error)?;
        let mut replayed = 0;
        for entry in replay {
            if applied_before(self, &entry).await? {
                continue;
            }
            replayed += 1;
            if let Err((message, _)) = apply(self, entry).await {
                tracing::warn!(%message, "A journaled edit was refused when it was applied again");
            }
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(io_error)?;
        file.set_len(0).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        let pending = Arc::new(AtomicU64::new(0));
        let stats = Arc::new(Stats::default());
        let (jobs, queue) = tasks::unbounded_channel();
        let (writer, appends) = mpsc::channel();
        let worker = {
            let pending = Arc::clone(&pending);
            let stats = Arc::clone(&stats);
            thread::Builder::new()
                .name("lince-edit-journal".into())
                .spawn(move || write(file, &appends, &jobs, &pending, &stats))
                .map_err(io_error)?
        };
        tokio::spawn(applier(
            Arc::downgrade(self),
            queue,
            Arc::clone(&pending),
            Arc::clone(&stats),
        ));
        let journal = EditJournal {
            shared: Arc::new(Shared {
                path,
                writer: Mutex::new(Some(writer)),
                worker: Mutex::new(Some(worker)),
                pending,
                #[cfg(feature = "measure")]
                stats,
            }),
        };
        self.edit_journal
            .set(journal)
            .map_err(|_| EngineError::Consequence("An edit journal is already open".into()))?;
        Ok(replayed)
    }

    pub fn edit_journal(&self) -> Option<&EditJournal> {
        self.edit_journal.get()
    }

    pub async fn journal_edit(
        &self,
        request: Request,
        actor: Option<&str>,
    ) -> Result<oneshot::Receiver<Applied>, EngineError> {
        if !nucleus::valid_uid(&request.id, "op") || !nucleus::valid_uid(&request.record_uid, "r") {
            return Err(EngineError::Consequence(
                "A property change needs durable Record and change identities".into(),
            ));
        }
        let journal = self
            .edit_journal
            .get()
            .ok_or_else(|| EngineError::Consequence("No edit journal is open".into()))?;
        journal
            .append(Entry {
                actor: actor.map(str::to_owned),
                request,
            })
            .await
    }
}

fn io_error(error: io::Error) -> EngineError {
    EngineError::Consequence(format!("The edit journal is unavailable: {error}"))
}

pub async fn recover_copy(engine: &Engine, path: &Path) -> Result<Vec<String>, EngineError> {
    let entries = read(path).map_err(io_error)?;
    let mut bytes = 0u64;
    let mut edits = Vec::new();
    for entry in entries {
        bytes = bytes.checked_add(frame(&entry)?.len() as u64).ok_or_else(stopped)?;
        if !applied_before(engine, &entry).await? {
            apply(engine,entry.clone()).await.map_err(|(why,_)|EngineError::Consequence(why))?;
            if !applied_before(engine,&entry).await? {
                return Err(EngineError::Consequence("Record edit recovery left no receipt".into()));
            }
        }
        edits.push(entry.request.id);
    }
    if path.try_exists().map_err(io_error)? && std::fs::metadata(path).map_err(io_error)?.len()!=bytes {
        return Err(EngineError::Consequence("Incomplete Record edit journal. Recover the original Cell first.".into()));
    }
    Ok(edits)
}

fn write(
    mut file: File,
    appends: &mpsc::Receiver<Append>,
    jobs: &tasks::UnboundedSender<Job>,
    pending: &AtomicU64,
    stats: &Stats,
) {
    let mut size = 0u64;
    while let Ok(first) = appends.recv() {
        let started = Instant::now();
        let mut bytes = first.frame.len();
        let mut batch = vec![first];
        while bytes < GATHER_BYTES {
            let Some(left) = GATHER.checked_sub(started.elapsed()) else {
                break;
            };
            match appends.recv_timeout(left) {
                Ok(append) => {
                    bytes += append.frame.len();
                    batch.push(append);
                }
                Err(_) => break,
            }
        }
        if size >= EMPTY_AFTER_BYTES
            && pending.load(Ordering::Acquire) == batch.len() as u64
            && file.set_len(0).is_ok()
        {
            size = 0;
            stats.emptied();
        }
        let mut buffer = Vec::with_capacity(bytes);
        for append in &batch {
            buffer.extend_from_slice(&append.frame);
        }
        let result = file.write_all(&buffer).and_then(|()| file.sync_data());
        stats.flushed();
        match result {
            Ok(()) => {
                size += buffer.len() as u64;
                stats.appended(batch.len() as u64);
                for append in batch {
                    let _ = append.saved.send(Ok(()));
                    let job = Job {
                        entry: append.entry,
                        applied: Some(append.applied),
                    };
                    if jobs.send(job).is_err() {
                        pending.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }
            Err(error) => {
                for append in batch {
                    pending.fetch_sub(1, Ordering::AcqRel);
                    let _ = append
                        .saved
                        .send(Err(io::Error::new(error.kind(), error.to_string())));
                }
            }
        }
    }
}

async fn applier(
    engine: Weak<Engine>,
    mut queue: tasks::UnboundedReceiver<Job>,
    pending: Arc<AtomicU64>,
    stats: Arc<Stats>,
) {
    while let Some(job) = queue.recv().await {
        let Some(engine) = engine.upgrade() else {
            break;
        };
        let applied = apply(&engine, job.entry).await;
        drop(engine);
        pending.fetch_sub(1, Ordering::AcqRel);
        stats.applied();
        if let Some(sender) = job.applied {
            let _ = sender.send(applied);
        }
    }
}

async fn applied_before(engine: &Engine, entry: &Entry) -> Result<bool, EngineError> {
    let found: Option<i64> = store::sqlx::query_scalar(
        "SELECT 1 FROM record_change_receipt WHERE actor = ? AND change_uid = ?",
    )
    .bind(entry.actor.as_deref().unwrap_or(""))
    .bind(&entry.request.id)
    .fetch_optional(&engine.store.pool)
    .await?;
    Ok(found.is_some())
}

async fn apply(engine: &Engine, entry: Entry) -> Applied {
    engine
        .act(
            Action::ChangeRecord {
                request: entry.request,
            },
            entry.actor,
        )
        .await
        .map_err(|error| (error.to_string(), error.code().map(str::to_owned)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_change::Mutation;

    fn entry(index: usize) -> Entry {
        Entry {
            actor: None,
            request: Request {
                id: format!("op_{index:026}"),
                record_uid: "r_00000000000000000000000000".into(),
                mutation: Mutation::Quantity {
                    value: index.to_string(),
                },
            },
        }
    }

    #[test]
    fn frames_read_back_until_the_first_torn_one() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE);
        let mut bytes = Vec::new();
        for index in 0..3 {
            bytes.extend(frame(&entry(index)).unwrap());
        }
        let whole = bytes.len();
        bytes.extend(&frame(&entry(3)).unwrap()[..20]);
        std::fs::write(&path, &bytes).unwrap();
        let read_back = read(&path).unwrap();
        assert_eq!(read_back.len(), 3);
        assert_eq!(read_back[2].request.id, entry(2).request.id);
        let mut corrupted = bytes[..whole].to_vec();
        let last = corrupted.len() - 2;
        corrupted[last] ^= 0x55;
        std::fs::write(&path, &corrupted).unwrap();
        assert_eq!(read(&path).unwrap().len(), 2);
        assert!(read(&directory.path().join("absent")).unwrap().is_empty());
    }
}
