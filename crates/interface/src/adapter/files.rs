use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use engine::file_grants::{FileGrants, GrantToken, Mode, Scope as GrantScope};
use lince_content::term::{Cell, Grid, TermShared};
use lince_editor::files::Scope;
use lince_files::runs::{
    Ask, Change, CommandRunInfo, Created, DocInfo, DocLayout, Entry, FileOp, FilesRun, Found,
    FoundEntry, Listing, Mailbox, OUTPUT_END, OUTPUT_FOLLOWING, OUTPUT_LOADING, OUTPUT_PAUSED,
    OpDone, OutputView, Playback, Ticket, doc, place,
};
use transport::command::{Event, Request, Response, Run as HostRun};
use transport::terminal::commands::CommandHost;

use super::rows::Interner;
use super::runs::{Outcome, RunCtx, Work};
use crate::bus::{FetchId, MutationId, Progress, RecordId, Reply};

const UNKNOWN: &str = "This file grant is unknown or was withdrawn";
const OUTSIDE: &str = "The folder is outside what was granted";
const READ_ONLY: &str = "This folder was granted for reading only";
const PARTIAL_EVERY: Duration = Duration::from_millis(50);

struct Resolved {
    scope: Scope,
    path: PathBuf,
    writable: bool,
}

fn resolve(grants: &FileGrants, at: &str) -> Result<Resolved, String> {
    let (root, rel) = (place::root_of(at), place::rel_of(at));
    let token = root
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or(UNKNOWN)?;
    let grant = grants.grant(token).ok_or(UNKNOWN)?;
    if grant.scope != GrantScope::Folder {
        return Err("This grant is one file, not a folder".into());
    }
    if !rel.is_empty() && !place::valid_rel(rel) {
        return Err("The name is not a path inside its folder".into());
    }
    let scope = Scope::open(&grant.path)?;
    if scope.path != grant.path {
        return Err(OUTSIDE.into());
    }
    let path = if rel.is_empty() {
        scope.path.clone()
    } else {
        scope.path.join(rel)
    };
    Ok(Resolved {
        scope,
        path,
        writable: grant.mode == Mode::ReadWrite,
    })
}

fn writable(grants: &FileGrants, at: &str) -> Result<Resolved, String> {
    let resolved = resolve(grants, at)?;
    if resolved.writable {
        Ok(resolved)
    } else {
        Err(READ_ONLY.into())
    }
}

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, Arc<str>> {
    let flag = Arc::new(AtomicBool::new(false));
    let _cancel = Cancel(Arc::clone(&flag));
    match tokio::task::spawn_blocking(move || work(&flag)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(why)) => Err(Arc::from(why)),
        Err(_) => Err(Arc::from("The work on files ended unexpectedly")),
    }
}

fn entry(e: &lince_editor::explorer::Entry) -> Option<Entry> {
    let name = e.path.file_name()?.to_str()?;
    let meta = std::fs::symlink_metadata(&e.path).ok();
    let modified_ms = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Some(Entry {
        name: Arc::from(name),
        directory: e.directory,
        link: e.link,
        size: meta.map_or(0, |m| m.len()),
        modified_ms,
    })
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn list(
    grants: &FileGrants,
    dir: &str,
    ignored: bool,
    ctx: &RunCtx,
    cancel: &AtomicBool,
) -> Result<Listing, String> {
    let at = resolve(grants, dir)?;
    let mut entries: Vec<Entry> = Vec::new();
    let mut truncated = false;
    let mut shown = Instant::now();
    lince_editor::explorer::list_batches(&at.scope, &at.path, ignored, cancel, |batch| {
        truncated |= batch.truncated;
        entries.extend(batch.entries.iter().filter_map(entry));
        if !batch.finished && shown.elapsed() >= PARTIAL_EVERY {
            shown = Instant::now();
            let mut so_far = entries.clone();
            sort(&mut so_far);
            ctx.progress(Progress {
                done: so_far.len() as u64,
                total: 0,
                note: None,
                partial: Some(Reply::new(Listing {
                    entries: so_far,
                    truncated: false,
                })),
            });
        }
        !cancel.load(Ordering::Acquire)
    })?;
    sort(&mut entries);
    Ok(Listing { entries, truncated })
}

fn search(
    grants: &FileGrants,
    roots: &[Arc<str>],
    query: &str,
    ignored: bool,
    cancel: &AtomicBool,
) -> Result<Found, String> {
    const MOST: usize = 1_000;
    let mut found = Found::default();
    for (i, root) in roots.iter().enumerate() {
        let at = resolve(grants, root)?;
        let listing = lince_editor::explorer::search(&at.scope, query, ignored, cancel)?;
        found.truncated |= listing.truncated;
        for e in listing.entries {
            if found.entries.len() >= MOST {
                found.truncated = true;
                return Ok(found);
            }
            let Some(path) = e
                .path
                .strip_prefix(&at.scope.path)
                .ok()
                .and_then(|p| p.to_str())
                .filter(|p| place::valid_rel(p))
            else {
                continue;
            };
            found.entries.push(FoundEntry {
                root: i as u32,
                path: Arc::from(path),
                directory: e.directory,
                link: e.link,
            });
        }
    }
    Ok(found)
}

fn inside(scope: &Scope, path: &std::path::Path) -> Result<Arc<str>, String> {
    path.strip_prefix(&scope.path)
        .ok()
        .and_then(|p| p.to_str())
        .filter(|p| place::valid_rel(p))
        .map(Arc::from)
        .ok_or_else(|| OUTSIDE.to_string())
}

mod operations;
pub(crate) use operations::prepare_change;

fn change(grants: &FileGrants, op: FileOp) -> Result<OpDone, String> {
    prepare_change(grants, op)?.commit()
}

async fn watch(grants: FileGrants, dirs: Vec<Arc<str>>, ctx: RunCtx) -> Outcome {
    let mailbox: Arc<Mailbox<Change>> = Arc::default();
    let reply = Reply::new(Arc::clone(&mailbox));
    let tell = |changes: Vec<Change>| {
        if mailbox.put(changes) {
            ctx.progress(Progress {
                done: 0,
                total: 0,
                note: None,
                partial: Some(reply.clone()),
            });
        }
    };
    let woken = Arc::new(tokio::sync::Notify::new());
    let wake = Arc::clone(&woken);
    let (mut watching, by_path, problem) = blocking(move |_| {
        let mut watching = lince_editor::watch::Watch::new(move || wake.notify_one())?;
        let mut by_path: HashMap<PathBuf, Arc<str>> = HashMap::new();
        let mut wanted = BTreeSet::new();
        let mut problem = None;
        for dir in dirs {
            match resolve(&grants, &dir) {
                Ok(at) => {
                    wanted.insert(at.path.clone());
                    by_path.insert(at.path, dir);
                }
                Err(why) => problem = Some(why),
            }
        }
        let limited = watching.set(wanted).err();
        Ok((watching, by_path, limited.or(problem)))
    })
    .await?;
    ctx.progress(Progress {
        done: 0,
        total: 0,
        note: None,
        partial: Some(reply.clone()),
    });
    if let Some(why) = problem {
        tell(vec![Change::Unavailable(Arc::from(why))]);
    }
    loop {
        woken.notified().await;
        let changes = watching.drain();
        let mut out: Vec<Change> = Vec::new();
        if changes.rescan {
            out.push(Change::Rescan);
        } else {
            let mut dirs: BTreeSet<&Arc<str>> = BTreeSet::new();
            for path in &changes.paths {
                dirs.extend(by_path.get(path));
                dirs.extend(path.parent().and_then(|p| by_path.get(p)));
            }
            out.extend(dirs.into_iter().map(|d| Change::Folder(Arc::clone(d))));
        }
        if let Some(why) = changes.error {
            out.push(Change::Unavailable(Arc::from(why)));
        }
        tell(out);
    }
}

pub(super) fn catalogue(query: &str) -> Option<Arc<str>> {
    (query == lince_files::operation::CATALOGUE)
        .then(|| Arc::from(r#"{"source":"record","fields":["uid","head","slug"],"limit":null}"#))
}

struct Commands {
    host: CommandHost,
    engine: Arc<engine::Engine>,
    command: String,
}

fn info(run: &HostRun) -> CommandRunInfo {
    CommandRunInfo {
        id: Arc::from(run.id.as_str()),
        script: Arc::from(run.script.as_str()),
        cwd: Arc::from(run.cwd.as_str()),
        started_ms: run.started_ms,
        finished_ms: run.finished_ms,
        exit_code: run.exit_code,
        error: run.error.as_deref().map(Arc::from),
    }
}

impl Commands {
    async fn request(&self, request: Request) -> Result<Response, Arc<str>> {
        self.host
            .request(&self.engine, request)
            .await
            .map_err(Arc::from)
    }

    async fn start(self, script: Arc<str>, cwd: Arc<str>) -> Outcome {
        match self
            .request(Request::Run {
                command: self.command.clone(),
                script: script.to_string(),
                cwd: cwd.to_string(),
            })
            .await?
        {
            Response::Started { run } => Ok(Some(Reply::new(info(&run)))),
            _ => Err(Arc::from("The Command did not start")),
        }
    }

    async fn stop(self, run: Arc<str>) -> Outcome {
        self.request(Request::Stop {
            command: self.command.clone(),
            run: run.to_string(),
        })
        .await
        .map(|_| None)
    }

    async fn input(self, run: Arc<str>, text: Arc<str>) -> Outcome {
        self.request(Request::Input {
            command: self.command.clone(),
            run: run.to_string(),
            data_base64: base64_encode(text.as_bytes()),
        })
        .await
        .map(|_| None)
    }

    async fn history(self, ctx: RunCtx) -> Outcome {
        let mailbox: Arc<Mailbox<Vec<CommandRunInfo>>> = Arc::default();
        let reply = Reply::new(Arc::clone(&mailbox));
        let mut changes = self
            .host
            .observe(&self.command, None)
            .map_err(Arc::<str>::from)?;
        let mut last: Option<Vec<CommandRunInfo>> = None;
        loop {
            let Response::History { runs } = self
                .request(Request::History {
                    command: self.command.clone(),
                })
                .await?
            else {
                return Err(Arc::from("The Command's runs could not be read"));
            };
            let runs: Vec<CommandRunInfo> = runs.iter().map(info).collect();
            if last.as_ref() != Some(&runs) {
                last = Some(runs.clone());
                if mailbox.put([runs]) {
                    ctx.progress(Progress {
                        done: 0,
                        total: 0,
                        note: None,
                        partial: Some(reply.clone()),
                    });
                }
            }
            if !changes.changed().await {
                return Ok(None);
            }
        }
    }

    async fn output(self, run: Arc<str>, ctx: RunCtx) -> Outcome {
        let blank = Cell::blank(
            lince_components::terminal::FG,
            lince_components::terminal::BG,
        );
        let shared = TermShared::new(Grid::new(OUTPUT_SIZE.0, OUTPUT_SIZE.1, blank));
        let playback: Arc<Playback> = Arc::default();
        let asked = Arc::new(tokio::sync::Notify::new());
        playback.on_ask({
            let asked = Arc::clone(&asked);
            move || asked.notify_one()
        });
        let reply = Reply::new(OutputView {
            screen: Arc::clone(&shared),
            playback: Arc::clone(&playback),
        });
        let say = |note: &str| {
            ctx.progress(Progress {
                done: 0,
                total: 0,
                note: Some(Arc::from(note)),
                partial: Some(reply.clone()),
            })
        };
        say(OUTPUT_LOADING);
        let mut changes = self
            .host
            .observe(&self.command, Some(&*run))
            .map_err(Arc::<str>::from)?;
        let mut vt = lince_components::terminal::Vt::new();
        let mut grid = Grid::new(OUTPUT_SIZE.0, OUTPUT_SIZE.1, blank);
        let mut offset = 0u64;
        let (mut follow, mut complete, mut pages) = (true, false, 0u32);
        loop {
            for ask in playback.take() {
                match ask {
                    Ask::Start => {
                        vt = lince_components::terminal::Vt::new();
                        let shift = grid.resize(OUTPUT_SIZE.0, OUTPUT_SIZE.1);
                        vt.fit(&grid, shift);
                        vt.feed(&mut grid, b"\x1bc\x1b[3J\x1b[2J\x1b[H");
                        shared.publish(&mut grid);
                        (offset, complete, follow, pages) = (0, false, false, 1);
                    }
                    Ask::Next => {
                        follow = false;
                        pages = pages.saturating_add(1);
                    }
                    Ask::Follow => follow = true,
                }
            }
            while !complete && (follow || pages > 0) {
                let Response::Output {
                    events,
                    next_offset,
                    complete: whole,
                } = self
                    .request(Request::Read {
                        command: self.command.clone(),
                        run: run.to_string(),
                        offset,
                    })
                    .await?
                else {
                    return Err(Arc::from("The run's output could not be read"));
                };
                for event in &events {
                    match event {
                        Event::Output { data_base64 } => vt.feed(&mut grid, &base64(data_base64)),
                        Event::Resize { cols, rows } => {
                            let shift = grid.resize(
                                (*cols).clamp(1, lince_content::term::MAX_SIDE),
                                (*rows).clamp(1, lince_content::term::MAX_SIDE),
                            );
                            vt.fit(&grid, shift);
                        }
                        Event::Started { .. } | Event::Finished { .. } => {}
                    }
                }
                shared.publish(&mut grid);
                pages = pages.saturating_sub(1);
                let advanced = next_offset != offset;
                offset = next_offset;
                complete = whole;
                if !advanced || playback.waiting() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            if complete {
                pages = 0;
            }
            if playback.waiting() {
                continue;
            }
            say(if complete {
                OUTPUT_END
            } else if follow {
                OUTPUT_FOLLOWING
            } else {
                OUTPUT_PAUSED
            });
            tokio::select! {
                () = asked.notified() => {}
                alive = changes.changed(), if follow && !complete => {
                    if !alive {
                        return Ok(Some(reply.clone()));
                    }
                }
            }
        }
    }
}

const OUTPUT_SIZE: (u16, u16) = (80, 24);

fn base64_encode(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (k, &b)| n | u32::from(b) << (16 - 8 * k));
        for k in 0..4 {
            out.push(if k <= chunk.len() {
                char::from(ABC[(n >> (18 - 6 * k) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

async fn command_new(
    engine: Arc<engine::Engine>,
    interner: Arc<std::sync::Mutex<Interner>>,
    head: Arc<str>,
) -> Outcome {
    let action = engine::actions::Action::CreateRecord {
        slug: None,
        kind: nucleus::RecordKind::Command,
        head: head.to_string(),
        body: String::new(),
        quantity: 0.0,
    };
    let outcome = engine
        .act(action, None)
        .await
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    let uid = outcome
        .created
        .ok_or_else(|| Arc::<str>::from("The Command was not created"))?;
    let id: RecordId = super::lock(&interner).id(&uid);
    Ok(Some(Reply::new(Created(id))))
}

mod docs {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use lince_files::runs::{DocInfo, DocLayout};

    pub enum Ask {
        Info,
        Keep,
        Layout {
            section: u32,
            width: u32,
        },
        Tile {
            section: u32,
            width: u32,
            index: u32,
        },
    }

    pub enum Answer {
        Kept(Arc<str>),
        Info(DocInfo),
        Layout(DocLayout),
        Tile(Arc<[u8]>),
    }

    pub struct Job {
        pub source: Arc<str>,
        pub ask: Ask,
        pub engine: Arc<engine::Engine>,
        pub runtime: tokio::runtime::Handle,
        pub reply: tokio::sync::oneshot::Sender<Result<Answer, String>>,
    }

    const OPEN: usize = 2;
    const IDLE: Duration = Duration::from_secs(60);

    static WORKER: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);

    pub fn send(job: Job) {
        let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
        let job = match worker.as_ref() {
            Some(tx) => match tx.send(job) {
                Ok(()) => return,
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("documents".into())
            .spawn(move || run(&rx));
        match started {
            Ok(_) => {
                let _ = tx.send(job);
                *worker = Some(tx);
            }
            Err(e) => {
                *worker = None;
                let _ = job
                    .reply
                    .send(Err(format!("The document reader could not start: {e}")));
            }
        }
    }

    fn run(rx: &mpsc::Receiver<Job>) {
        let mut open: Vec<(Arc<str>, lince_document::Reader, Arc<[u8]>)> = Vec::new();
        loop {
            let job = match rx.recv_timeout(IDLE) {
                Ok(job) => job,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
                    match rx.try_recv() {
                        Ok(job) => job,
                        Err(_) => {
                            *worker = None;
                            return;
                        }
                    }
                }
            };
            let result = answer(&mut open, &job);
            let _ = job.reply.send(result);
        }
    }

    fn answer(
        open: &mut Vec<(Arc<str>, lince_document::Reader, Arc<[u8]>)>,
        job: &Job,
    ) -> Result<Answer, String> {
        let at = match open.iter().position(|(s, _, _)| *s == job.source) {
            Some(i) => i,
            None => {
                let bytes = if job.source.starts_with("lince-blob:") {
                    Arc::from(
                        engine::sources::library()
                            .map_err(|e| e.to_string())?
                            .document_bytes(&job.source, lince_document::MAX_FILE_BYTES)?,
                    )
                } else {
                    job.runtime
                        .block_on(job.engine.fetch_bytes(
                            None,
                            &job.source,
                            lince_document::MAX_FILE_BYTES,
                        ))
                        .map_err(|e| e.to_string())?
                };
                let title = job
                    .source
                    .rsplit('/')
                    .next()
                    .filter(|n| !n.is_empty() && !n.starts_with("file:"))
                    .unwrap_or("Document");
                let reader = lince_document::Reader::from_bytes(bytes.to_vec(), title)?;
                if open.len() >= OPEN {
                    open.remove(0);
                }
                open.push((job.source.clone(), reader, bytes));
                open.len() - 1
            }
        };
        let entry = open.remove(at);
        open.push(entry);
        let (_, reader, bytes) = open.last_mut().ok_or("The document is not open")?;
        Ok(match job.ask {
            Ask::Keep => {
                let library = engine::sources::library().map_err(|e| e.to_string())?;
                let saved = library.retain_document(bytes, &job.source, reader.info.is_pdf())?;
                Answer::Kept(format!("lince-blob:{}", saved.hash).into())
            }
            Ask::Info => Answer::Info(DocInfo {
                title: Arc::from(reader.info.title.as_str()),
                sections: reader.info.sections.len() as u32,
                pdf: reader.info.is_pdf(),
            }),
            Ask::Layout { section, width } => {
                let layout = reader.layout(section as usize, width)?;
                Answer::Layout(DocLayout {
                    section,
                    width: layout.width,
                    height: layout.height,
                })
            }
            Ask::Tile {
                section,
                width,
                index,
            } => Answer::Tile(Arc::from(png(&reader.tile(
                section as usize,
                width,
                index,
            )?)?)),
        })
    }

    fn png(tile: &lince_document::Tile) -> Result<Vec<u8>, String> {
        use image::ImageEncoder;
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let mut out = Vec::with_capacity(tile.rgba.len() / 4);
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
            .write_image(
                &tile.rgba,
                tile.width,
                tile.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| e.to_string())?;
        Ok(out)
    }
}

async fn ask_document(
    engine: Arc<engine::Engine>,
    source: Arc<str>,
    ask: docs::Ask,
) -> Result<docs::Answer, Arc<str>> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    docs::send(docs::Job {
        source,
        ask,
        engine,
        runtime: tokio::runtime::Handle::current(),
        reply,
    });
    answer
        .await
        .map_err(|_| Arc::<str>::from("The document reader stopped"))?
        .map_err(Arc::from)
}

async fn document_info(engine: Arc<engine::Engine>, source: Arc<str>) -> Outcome {
    match ask_document(engine, source, docs::Ask::Info).await? {
        docs::Answer::Info(info) => Ok(Some(Reply::new::<DocInfo>(info))),
        _ => Err(Arc::from("The document could not be read")),
    }
}

async fn document_layout(
    engine: Arc<engine::Engine>,
    source: Arc<str>,
    section: u32,
    width: u32,
) -> Outcome {
    match ask_document(engine, source, docs::Ask::Layout { section, width }).await? {
        docs::Answer::Layout(layout) => Ok(Some(Reply::new::<DocLayout>(layout))),
        _ => Err(Arc::from("The page could not be laid out")),
    }
}

fn work(run: FilesRun, grants: FileGrants, ctx: RunCtx) -> Work {
    match run {
        FilesRun::List { dir, ignored } => Box::pin(async move {
            blocking(move |cancel| list(&grants, &dir, ignored, &ctx, cancel))
                .await
                .map(|l| Some(Reply::new(l)))
        }),
        FilesRun::Search {
            roots,
            query,
            ignored,
        } => Box::pin(async move {
            blocking(move |cancel| search(&grants, &roots, &query, ignored, cancel))
                .await
                .map(|f| Some(Reply::new(f)))
        }),
        FilesRun::Op(op) => Box::pin(async move {
            blocking(move |_| change(&grants, op))
                .await
                .map(|d| Some(Reply::new(d)))
        }),
        FilesRun::Watch { dirs } => Box::pin(watch(grants, dirs, ctx)),
        _ => Box::pin(async { Err(Arc::from("this run needs its Command")) }),
    }
}

impl super::Adapter {
    pub(super) fn files_run(
        &mut self,
        id: MutationId,
        record: Option<RecordId>,
        spec: &str,
    ) -> bool {
        let run = match FilesRun::parse(spec) {
            None => return false,
            Some(Err(why)) => {
                self.receipt(id, Err(Arc::from(why)));
                return true;
            }
            Some(Ok(run)) => run,
        };
        let engine = Arc::clone(&self.runtime.engine);
        if let FilesRun::CommandNew { head } = run {
            let interner = Arc::clone(&self.interner);
            self.runs.start(id, false, move |_ctx| {
                Box::pin(command_new(engine, interner, head))
            });
        } else if let FilesRun::KeepDocument { source } = run {
            self.runs.start(id, false, move |_ctx| {
                Box::pin(async move {
                    match ask_document(engine, source, docs::Ask::Keep).await? {
                        docs::Answer::Kept(saved) => Ok(Some(Reply::new(saved))),
                        _ => Err(Arc::from("The document could not be kept")),
                    }
                })
            });
        } else if let FilesRun::DocInfo { source } = run {
            self.runs.start(id, false, move |_ctx| {
                Box::pin(document_info(engine, source))
            });
        } else if let FilesRun::DocLayout {
            source,
            section,
            width,
        } = run
        {
            self.runs.start(id, false, move |_ctx| {
                Box::pin(document_layout(engine, source, section, width))
            });
        } else if run.of_command() {
            let Some(command) =
                record.and_then(|r| super::lock(&self.interner).uid(r).map(|u| u.to_string()))
            else {
                self.receipt(id, Err(Arc::from("A Command's run needs its Record")));
                return true;
            };
            let commands = Commands {
                host: self.runtime.commands.clone(),
                engine,
                command,
            };
            self.runs.start(id, false, move |ctx| match run {
                FilesRun::CommandLanguage { select } => Box::pin(async move {
                    use engine::commands::Language;
                    use lince_files::runs::{CommandLanguage, CommandSettings};
                    let select = select.map(|language| match language {
                        CommandLanguage::Bash => Language::Bash,
                        CommandLanguage::Lingua => Language::Lingua,
                    });
                    let (language, managed) = commands
                        .engine
                        .command_settings(&commands.command, select)
                        .await
                        .map_err(|e| Arc::from(e.to_string()))?;
                    Ok(Some(Reply::new(CommandSettings {
                        language: match language {
                            Language::Bash => CommandLanguage::Bash,
                            Language::Lingua => CommandLanguage::Lingua,
                        },
                        managed,
                    })))
                }) as Work,
                FilesRun::CommandStart { script, cwd } => {
                    Box::pin(commands.start(script, cwd)) as Work
                }
                FilesRun::CommandStop { run } => Box::pin(commands.stop(run)),
                FilesRun::CommandInput { run, text } => Box::pin(commands.input(run, text)),
                FilesRun::CommandOutput { run } => Box::pin(commands.output(run, ctx)),
                _ => Box::pin(commands.history(ctx)),
            });
        } else {
            let grants = engine.file_grants.clone();
            self.runs
                .start(id, false, move |ctx| work(run, grants, ctx));
        }
        true
    }
}

impl super::Adapter {
    pub(super) fn files_fetch(&mut self, id: FetchId, source: &str) -> bool {
        let Some((section, width, index, document)) = doc::parse_tile(source) else {
            return false;
        };
        let (engine, answers, turns) = (
            Arc::clone(&self.runtime.engine),
            self.fetched.clone(),
            Arc::clone(&self.fetching),
        );
        let document: Arc<str> = Arc::from(document);
        let task = tokio::spawn(async move {
            let _turn = turns.acquire_owned().await;
            let result = match ask_document(
                engine,
                document,
                docs::Ask::Tile {
                    section,
                    width,
                    index,
                },
            )
            .await
            {
                Ok(docs::Answer::Tile(bytes)) => Ok(bytes),
                Ok(_) => Err(Arc::from("The page could not be drawn")),
                Err(why) => Err(why),
            };
            let _ = answers.send((id, result));
        });
        self.fetches.insert(id, task.abort_handle());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::file_grants::Origin;

    fn grant(grants: &FileGrants, dir: &std::path::Path, mode: Mode) -> String {
        grants
            .mint(dir, mode, GrantScope::Folder, Origin::Picked, false)
            .expect("a grant")
            .source("")
    }

    #[test]
    fn a_granted_folder_lists_and_nothing_outside_it_does() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("src")).expect("src");
        std::fs::create_dir(dir.path().join(".lince-trash")).expect("trash");
        std::fs::write(dir.path().join("b.txt"), "bb").expect("b");
        std::fs::write(dir.path().join("a.log"), "a").expect("a");
        std::fs::write(dir.path().join(".gitignore"), "*.log\n").expect("ignore");
        let grants = FileGrants::default();
        let root = grant(&grants, dir.path(), Mode::Read);
        let at = resolve(&grants, &root).expect("the granted folder");
        assert!(!at.writable);
        let cancel = AtomicBool::new(false);
        let listing = lince_editor::explorer::list(&at.scope, &at.path, false).expect("a listing");
        let mut entries: Vec<Entry> = listing.entries.iter().filter_map(entry).collect();
        sort(&mut entries);
        assert_eq!(
            entries
                .iter()
                .map(|e| (&*e.name, e.directory, e.size))
                .collect::<Vec<_>>(),
            [
                ("src", true, entries[0].size),
                (".gitignore", false, 6),
                ("b.txt", false, 2)
            ]
        );
        let found =
            search(&grants, &[Arc::from(root.as_str())], "B.T", false, &cancel).expect("a search");
        assert_eq!(
            found.entries,
            [FoundEntry {
                root: 0,
                path: "b.txt".into(),
                directory: false,
                link: false
            }]
        );
        assert!(
            resolve(&grants, &format!("{root}/../x")).is_err(),
            "a path that leaves the folder"
        );
        assert!(
            resolve(&grants, "file:00000000000000000000000000000000").is_err(),
            "an unknown grant"
        );
        assert!(resolve(&grants, "/etc").is_err(), "a path is not a place");
        let file = grants
            .mint(
                &dir.path().join("b.txt"),
                Mode::Read,
                GrantScope::File,
                Origin::Picked,
                false,
            )
            .expect("a file's grant")
            .source("");
        assert!(
            resolve(&grants, &file).is_err(),
            "a file's grant is not a folder"
        );
        assert_eq!(
            change(
                &grants,
                FileOp::NewFolder {
                    dir: root.as_str().into(),
                    name: "docs".into()
                }
            ),
            Err(READ_ONLY.into()),
            "a grant for reading changes nothing"
        );
    }

    #[test]
    fn base64_reads_padded_and_unpadded_text() {
        assert_eq!(base64("aGVsbG8="), b"hello");
        assert_eq!(base64("aGVsbG8"), b"hello");
        assert_eq!(base64("AAEC/w=="), [0, 1, 2, 255]);
        assert!(base64("").is_empty());
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(&[0, 1, 2, 255]), "AAEC/w==");
        assert_eq!(base64_encode(b"abc"), "YWJj");
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64(&base64_encode("ls -l\r".as_bytes())), b"ls -l\r");
        assert_eq!(catalogue(lince_files::operation::CATALOGUE).is_some(), true);
        assert_eq!(catalogue("karma rules"), None);
    }

    #[test]
    fn changes_of_files_stay_inside_their_grant() {
        let dir = tempfile::tempdir().expect("a folder");
        let grants = FileGrants::default();
        let root: Arc<str> = grant(&grants, dir.path(), Mode::ReadWrite).into();
        let made = change(
            &grants,
            FileOp::NewFolder {
                dir: root.clone(),
                name: "docs".into(),
            },
        )
        .expect("a folder");
        assert_eq!(
            made,
            OpDone::Created {
                place: place::join(&root, "docs")
            }
        );
        let file = change(
            &grants,
            FileOp::NewFile {
                dir: place::join(&root, "docs"),
                name: "a.txt".into(),
            },
        )
        .expect("a file");
        assert_eq!(
            file,
            OpDone::Created {
                place: place::join(&root, "docs/a.txt")
            }
        );
        assert!(
            change(
                &grants,
                FileOp::NewFile {
                    dir: place::join(&root, "docs"),
                    name: "a.txt".into()
                }
            )
            .is_err(),
            "nothing is overwritten"
        );
        let renamed = change(
            &grants,
            FileOp::Move {
                entry: place::join(&root, "docs/a.txt"),
                to: place::join(&root, "docs/b.txt"),
            },
        )
        .expect("a rename");
        assert_eq!(
            renamed,
            OpDone::Moved {
                from: place::join(&root, "docs/a.txt"),
                to: place::join(&root, "docs/b.txt")
            }
        );
        assert!(dir.path().join("docs/b.txt").is_file() && !dir.path().join("docs/a.txt").exists());
        let OpDone::Trashed { ticket } = change(
            &grants,
            FileOp::Trash {
                entry: place::join(&root, "docs/b.txt"),
            },
        )
        .expect("a deletion") else {
            panic!("a ticket")
        };
        assert_eq!((&*ticket.root, &*ticket.original), (&*root, "docs/b.txt"));
        assert!(
            ticket.stored.starts_with(".lince-trash/") && !dir.path().join("docs/b.txt").exists()
        );
        let back = change(&grants, FileOp::Restore { ticket }).expect("the undo");
        assert_eq!(
            back,
            OpDone::Restored {
                place: place::join(&root, "docs/b.txt")
            }
        );
        assert!(dir.path().join("docs/b.txt").is_file());
        assert!(
            change(
                &grants,
                FileOp::Trash {
                    entry: root.clone()
                }
            )
            .is_err(),
            "a root is never deleted"
        );
    }
}
