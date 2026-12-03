//! Periodic checks for configured folders. A notification marks work pending;
//! it never starts another pass. A missed filesystem notification is recovered
//! by the occasional full reconciliation.
use super::*;
use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
use notify::{Config, EventKind, PollWatcher, RecursiveMode, Watcher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RECOVERY_INTERVAL: Duration = Duration::from_secs(300);

// A bulk import can contain thousands of Records in one document. Space out
// its queries even when a user picks the fastest folder interval.
tokio::task_local! { static WORK: std::cell::Cell<(tokio::time::Instant, usize)>; }
const BATCH: usize = 128;
const WINDOW: Duration = Duration::from_millis(250);

pub(super) async fn pace(items: usize) {
    let now = tokio::time::Instant::now();
    let deadline = WORK.try_with(|work| {
        let (mut start, mut used) = work.get();
        if now >= start + WINDOW {
            start = now;
            used = 0;
        }
        if used + items > BATCH {
            start += WINDOW;
            used = 0;
        }
        work.set((start, used + items));
        start
    });
    if let Ok(deadline) = deadline
        && deadline > now
    {
        tokio::time::sleep_until(deadline).await;
    }
}

struct FolderChanges {
    _watcher: Box<dyn Watcher + Send>,
    dirty: Arc<AtomicBool>,
}

fn relevant(event: &notify::Event, root: &Path, recursive: bool) -> bool {
    if event.need_rescan() || event.paths.is_empty() {
        return true;
    }
    if matches!(event.kind, EventKind::Access(_))
        && !matches!(
            event.kind,
            EventKind::Access(AccessKind::Close(AccessMode::Write))
        )
    {
        return false;
    }
    if recursive
        && matches!(
            event.kind,
            EventKind::Create(CreateKind::Folder)
                | EventKind::Remove(RemoveKind::Folder | RemoveKind::Any)
                | EventKind::Modify(ModifyKind::Name(_))
        )
    {
        return true;
    }
    event.paths.iter().any(|path| {
        path == root
            || matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("md" | "lingua")
            )
    })
}

impl FolderChanges {
    fn open(dir: &Path, recursive: bool, interval: Duration) -> notify::Result<Self> {
        let dirty = Arc::new(AtomicBool::new(true));
        let observed = dirty.clone();
        let root = dir.to_owned();
        let observe = move |event: notify::Result<notify::Event>| {
            if event
                .as_ref()
                .map_or(true, |event| relevant(event, &root, recursive))
            {
                observed.store(true, Ordering::Release);
            }
        };
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        let native = notify::recommended_watcher(observe.clone()).and_then(|mut watcher| {
            watcher.watch(dir, mode)?;
            Ok(watcher)
        });
        let watcher: Box<dyn Watcher + Send> = match native {
            Ok(watcher) => Box::new(watcher),
            Err(_) => {
                let mut watcher =
                    PollWatcher::new(observe, Config::default().with_poll_interval(interval))?;
                watcher.watch(dir, mode)?;
                Box::new(watcher)
            }
        };
        Ok(Self {
            _watcher: watcher,
            dirty,
        })
    }
}

pub(super) async fn run(
    engine: Arc<Engine>,
    dir: PathBuf,
    organ: String,
    interval: Duration,
    binding: Option<DirectorySync>,
    stop: impl std::future::Future,
) {
    let interval = interval.max(Duration::from_secs(1));
    let mut state = FileSyncState::new();
    let mut folder = None;
    let mut previous = None;
    let mut failures = 0u32;
    let mut clean = false;
    let mut recovered = Instant::now();
    let mut next = tokio::time::Instant::now();
    tokio::pin!(stop);
    loop {
        // Initial reconciliation also covers edits made while the Cell was stopped.
        tokio::select! { biased; _ = &mut stop => return, _ = tokio::time::sleep_until(next) => {} }
        next = tokio::time::Instant::now() + interval;
        if recovered.elapsed() >= RECOVERY_INTERVAL {
            folder = None;
            previous = None;
            recovered = Instant::now();
        }
        if folder.is_none() {
            folder = FolderChanges::open(&dir, binding.is_some(), interval).ok();
        }
        let disk_changed = folder
            .as_ref()
            .is_none_or(|f| f.dirty.swap(false, Ordering::AcqRel));
        let origin = binding
            .as_ref()
            .map_or(nucleus::sync::PERSONAL_FILE_ORIGIN, |item| &item.uid);
        let version = store::sqlx::query_as::<_, (i64, i64, Vec<u8>)>(
            "SELECT revision, coalesce((SELECT revision FROM projection_file_sync_revision WHERE scope=?), 0), generation
             FROM projection_file_sync_revision WHERE scope=''",
        )
        .bind(origin)
        .fetch_one(&engine.store.pool)
        .await
        .ok();
        if !disk_changed && version.is_some() && version == previous {
            continue;
        }
        let _permit = tokio::select! { biased; _ = &mut stop => return, permit = engine.file_sync_pass_lock.lock() => permit };
        state.lingua.disk_only = clean && version.is_some() && previous == version;
        let tick: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<FileSyncReport, EngineError>> + Send + '_>,
        > = Box::pin(engine.file_sync_tick_with(&dir, &organ, &mut state, binding.as_ref()));
        let result = WORK
            .scope(std::cell::Cell::new((tokio::time::Instant::now(), 0)), tick)
            .await;
        // A full reconciliation already covers missed changes. Give a large
        // folder a full recovery interval after it finishes, even if scanning
        // it took longer than that interval.
        if result.is_ok() && !state.lingua.disk_only {
            recovered = Instant::now();
        }
        clean = result
            .as_ref()
            .is_ok_and(|report| report.conflicts.is_empty());
        if result.is_err() {
            failures = failures.saturating_add(1).min(6);
        } else {
            failures = 0;
        }
        // Sample the revision before doing work. Concurrent commits and writes
        // from the pass itself remain visible at the next check.
        previous = match result {
            Ok(_)
                if !state.known.values().any(|f| f.missing_ticks == 1)
                    && !state.lingua.pending_deletion() =>
            {
                version
            }
            _ => None,
        };
        let retry = Duration::from_secs(if failures == 0 { 0 } else { 1 << failures });
        next = tokio::time::Instant::now() + interval.max(retry);
    }
}
