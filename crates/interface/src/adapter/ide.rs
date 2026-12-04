//! The IDE's runs (`lince_ide::runs`), carried out by the adapter (C-122, as `runs`): a
//! project folder listed, the search through a project's files, the files in tabs watched on
//! disk, and the language tools — a formatter or a linter fed through standard input, a language
//! server connected, told of edits and asked for completions and formatting.
//!
//! **Every place is resolved inside its grant** (`05u` #40): a grant's source and, for a granted
//! folder, a path inside it. A folder is opened as a capability (`lince_editor::files::Scope`),
//! as the Files components' runs do; a granted folder that is no longer itself is refused.
//!
//! **The language tools are programs the user installed and named.** They run in the project of
//! the file: the granted folder, or the folder of a file granted alone. A language server is
//! `lince_editor::lsp`'s client (its two worker threads start with the first server and stay);
//! one server serves a language in a project, kept in [`sessions`] for as long as the run that
//! connected it is under way. A request (a completion, a formatting) first tells the server the
//! text it is about, then waits at most [`ANSWER`] for the answer.
//!
//! **Recovery drafts** are files of the Program's data directory (`<data>/ide-drafts/`, which
//! [`keep_drafts`] names at start; a run without it keeps none): one JSON file per edited file,
//! named by a hash of its place, written whole beside itself, made owner-only and renamed over
//! the one before. A draft names its file by the place it was edited through, never a path.
//!
//! Blocking work runs on the runtime's blocking threads and ends when the run is stopped.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use engine::file_grants::{FileGrants, GrantToken, Scope as GrantScope};
use lince_editor::files::Scope;
use lince_editor::lsp::{self, Client};
use lince_ide::runs::{
    Completion, Completions, Diagnostic, Draft, Drafts, Edits, Entry, IdeRun, Listing,
    MAX_DRAFT_BYTES, Mailbox, Match, Matches, ServerEvent, TextEdit, ToolOutput, place,
};

use super::runs::{Outcome, Run, RunCtx, Work};
use crate::bus::{Progress, Reply};

const UNKNOWN: &str = "This file grant is unknown or was withdrawn";
const OUTSIDE: &str = "The folder is outside what was granted";
const NOT_CONNECTED: &str = "Connect the installed language server first";
/// How long a request waits for the server's answer.
const ANSWER: Duration = Duration::from_secs(10);
/// The folder of the Program's data directory the recovery drafts are kept in.
pub const DRAFTS_DIR: &str = "ide-drafts";
/// The most drafts given back at once.
const MAX_DRAFTS: usize = 64;

/// Where the recovery drafts are kept, once the Program said so.
static DRAFTS: OnceLock<PathBuf> = OnceLock::new();

/// Recovery drafts are kept in `dir` (the Program's `<data>/ide-drafts`), from now on.
pub fn keep_drafts(dir: PathBuf) {
    let _ = DRAFTS.set(dir);
}

fn drafts_dir() -> Result<&'static Path, String> {
    DRAFTS
        .get()
        .map(PathBuf::as_path)
        .ok_or_else(|| "Recovery drafts are not kept in this run".to_string())
}

/// The draft file of the file at place `file`: named by a hash of the place (FNV-1a, the same
/// in every run).
fn draft_path(dir: &Path, file: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in file.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    dir.join(format!("{h:016x}.json"))
}

/// Keeps `text` as the draft of `file`: written whole beside itself, owner-only, then renamed
/// over the draft before.
fn draft_save(dir: &Path, file: &str, name: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let said = |e: std::io::Error| e.to_string();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(said)?;
    let path = draft_path(dir, file);
    let beside = path.with_extension("tmp");
    let bytes = serde_json::json!({ "file": file, "name": name, "text": text }).to_string();
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&beside)
        .map_err(said)?;
    out.write_all(bytes.as_bytes()).map_err(said)?;
    out.sync_all().map_err(said)?;
    drop(out);
    std::fs::rename(&beside, &path).map_err(said)
}

/// Drops the draft of `file`; none kept is no error.
fn draft_drop(dir: &Path, file: &str) -> Result<(), String> {
    match std::fs::remove_file(draft_path(dir, file)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// The drafts kept in `dir`, by name: a file that is not a regular file, is over the limit or
/// does not read as a draft is left where it is and left out.
fn drafts(dir: &Path) -> Result<Drafts, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Drafts::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut found: Vec<Draft> = Vec::new();
    for entry in entries.flatten() {
        if found.len() >= MAX_DRAFTS {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 6 * MAX_DRAFT_BYTES as u64 + 8192 {
            continue;
        }
        let Some(v) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        else {
            continue;
        };
        let (Some(file), Some(name), Some(text)) = (
            v.get("file").and_then(|f| f.as_str()),
            v.get("name").and_then(|n| n.as_str()),
            v.get("text").and_then(|t| t.as_str()),
        ) else {
            continue;
        };
        if place::is_place(file) && !name.is_empty() && text.len() <= MAX_DRAFT_BYTES {
            found.push(Draft {
                file: Arc::from(file),
                name: Arc::from(name),
                text: Arc::from(text),
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.file.cmp(&b.file)));
    Ok(Drafts(found))
}

/// A place resolved inside its grant.
struct At {
    /// The project it lies in: the granted folder, or the folder of a file granted alone.
    root: PathBuf,
    /// The file or folder itself.
    path: PathBuf,
    /// The granted folder as a capability; `None` for a file granted alone.
    scope: Option<Scope>,
}

/// Resolves `at` (`file:<token>` or `file:<token>/<path>`) inside its grant.
fn resolve(grants: &FileGrants, at: &str) -> Result<At, String> {
    let (root, rel) = (place::root_of(at), place::rel_of(at));
    let token = root
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or(UNKNOWN)?;
    let grant = grants.grant(token).ok_or(UNKNOWN)?;
    if grant.scope == GrantScope::File {
        if !rel.is_empty() {
            return Err("This grant is one file, not a folder".into());
        }
        let root = grant.path.parent().map(Path::to_path_buf).ok_or(OUTSIDE)?;
        return Ok(At {
            root,
            path: grant.path,
            scope: None,
        });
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
    Ok(At {
        root: scope.path.clone(),
        path,
        scope: Some(scope),
    })
}

/// Sets the flag of blocking work when the run that waits for it is dropped (stopped).
struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Blocking work of a run, on the runtime's blocking threads; its flag is set when the run is
/// stopped.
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

fn failed(why: String) -> Arc<str> {
    Arc::from(why)
}

/// A folder's entries: folders first, then by name; a name that is not UTF-8 cannot be a place
/// and is left out.
fn list(grants: &FileGrants, dir: &str, ignored: bool) -> Result<Listing, String> {
    let at = resolve(grants, dir)?;
    let scope = at
        .scope
        .as_ref()
        .ok_or("This grant is one file, not a folder")?;
    let listing = lince_editor::explorer::list(scope, &at.path, ignored)?;
    let mut entries: Vec<Entry> = listing
        .entries
        .iter()
        .filter_map(|e| {
            Some(Entry {
                name: Arc::from(e.path.file_name()?.to_str()?),
                directory: e.directory,
            })
        })
        .filter(|e| place::valid_name(&e.name))
        .collect();
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(Listing {
        entries,
        truncated: listing.truncated,
    })
}

/// The lines of the files under `roots` that hold `query`, each named as a place inside its
/// root's grant.
fn search(
    grants: &FileGrants,
    roots: &[Arc<str>],
    query: &str,
    case: bool,
    word: bool,
    ignored: bool,
    cancel: &AtomicBool,
) -> Result<Matches, String> {
    let mut resolved: Vec<(PathBuf, &Arc<str>)> = Vec::new();
    for root in roots {
        let at = resolve(grants, root)?;
        if at.scope.is_none() {
            return Err("This grant is one file, not a folder".into());
        }
        resolved.push((at.path, root));
    }
    let options = lince_editor::search::Options {
        case_sensitive: case,
        whole_word: word,
    };
    let found = lince_editor::project_search::search(
        resolved.iter().map(|(p, _)| p.clone()).collect(),
        query,
        options,
        ignored,
        cancel,
    )?;
    let rows = found
        .rows
        .into_iter()
        .filter_map(|m| {
            let (dir, root) = resolved.iter().find(|(p, _)| *p == m.root)?;
            let rel = m
                .path
                .strip_prefix(dir)
                .ok()?
                .to_str()
                .filter(|r| place::valid_rel(r))?;
            Some(Match {
                file: place::join(root, rel),
                line: m.line as u32,
                column: m.column as u32,
                text: Arc::from(m.text),
            })
        })
        .collect();
    Ok(Matches {
        rows,
        limited: found.limited,
    })
}

/// A watch of `files`: each change the operating system reports in a file's folder that names
/// the file puts the file in the run's mailbox. It never ends by itself: stopping the run drops
/// the watches.
async fn watch(grants: FileGrants, files: Vec<Arc<str>>, ctx: RunCtx) -> Outcome {
    let mailbox: Arc<Mailbox<Arc<str>>> = Arc::default();
    let reply = Reply::new(Arc::clone(&mailbox));
    let woken = Arc::new(tokio::sync::Notify::new());
    let wake = Arc::clone(&woken);
    let (mut watching, by_path) = blocking(move |_| {
        let mut watching = lince_editor::watch::Watch::new(move || wake.notify_one())?;
        let mut by_path: HashMap<PathBuf, Arc<str>> = HashMap::new();
        let mut folders = BTreeSet::new();
        for file in files {
            if let Ok(at) = resolve(&grants, &file) {
                if let Some(folder) = at.path.parent() {
                    folders.insert(folder.to_path_buf());
                }
                by_path.insert(at.path, file);
            }
        }
        watching.set(folders)?;
        Ok((watching, by_path))
    })
    .await?;
    ctx.progress(Progress {
        done: 0,
        total: 0,
        note: None,
        partial: Some(reply.clone()),
    });
    loop {
        woken.notified().await;
        let changes = watching.drain();
        let changed: Vec<Arc<str>> = if changes.rescan {
            by_path.values().cloned().collect()
        } else {
            changes
                .paths
                .iter()
                .filter_map(|p| by_path.get(p).cloned())
                .collect()
        };
        if mailbox.put(changed) {
            ctx.progress(Progress {
                done: 0,
                total: 0,
                note: None,
                partial: Some(reply.clone()),
            });
        }
        if let Some(why) = changes.error {
            return Err(Arc::from(why));
        }
    }
}

fn command(c: &[Arc<str>]) -> Vec<String> {
    c.iter().map(|a| a.to_string()).collect()
}

/// A formatter or a linter: the program in the file's project, the text on its standard input.
async fn tool(
    grants: FileGrants,
    file: Arc<str>,
    program: Vec<Arc<str>>,
    text: Arc<str>,
) -> Outcome {
    let at = blocking(move |_| resolve(&grants, &file)).await?;
    let out = lince_editor::tooling::run(command(&program), at.root, (&*text).into())
        .await
        .map_err(failed)?;
    Ok(Some(Reply::new(ToolOutput {
        success: out.success,
        stdout: Arc::from(out.stdout),
        stderr: Arc::from(out.stderr),
    })))
}

/// What a waiting request hears.
enum Answer {
    Completions(Vec<lsp::Completion>),
    Formatted(Vec<lince_editor::Edit>),
    Error(String),
}

/// A connected language server: one language in one project.
struct Session {
    client: Client,
    /// The requests waiting for their answers, by token.
    waiting: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Answer>>>,
    /// The files it was told of, by path, as the places the IDE names them by.
    files: Mutex<HashMap<PathBuf, Arc<str>>>,
    revision: AtomicU64,
    token: AtomicU64,
}

type Key = (PathBuf, String);

/// The connected servers, by project and language.
fn sessions() -> &'static Mutex<HashMap<Key, Arc<Session>>> {
    static SESSIONS: OnceLock<Mutex<HashMap<Key, Arc<Session>>>> = OnceLock::new();
    SESSIONS.get_or_init(Mutex::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes a session out of the table when the run that connected it ends (stopped, or failed),
/// unless a newer one took its place.
struct Disconnect(Key, Arc<Session>);

impl Drop for Disconnect {
    fn drop(&mut self) {
        let mut all = lock(sessions());
        if all.get(&self.0).is_some_and(|s| Arc::ptr_eq(s, &self.1)) {
            all.remove(&self.0);
        }
    }
}

fn edits(list: Vec<lince_editor::Edit>) -> Vec<TextEdit> {
    list.into_iter()
        .map(|e| TextEdit {
            range: e.range,
            text: Arc::from(e.text),
        })
        .collect()
}

/// Starts the server and follows it: what it says by itself goes to the run's mailbox, and its
/// answers to the requests that wait for them. It ends when the server fails, with why.
async fn connect(
    grants: FileGrants,
    file: Arc<str>,
    language: Arc<str>,
    program: Vec<Arc<str>>,
    ctx: RunCtx,
) -> Outcome {
    let at = blocking(move |_| resolve(&grants, &file)).await?;
    let key: Key = (at.root.clone(), language.to_string());
    let woken = Arc::new(tokio::sync::Notify::new());
    let wake = Arc::clone(&woken);
    let client =
        Client::start(command(&program), at.root, move || wake.notify_one()).map_err(failed)?;
    let session = Arc::new(Session {
        client,
        waiting: Mutex::default(),
        files: Mutex::default(),
        revision: AtomicU64::new(0),
        token: AtomicU64::new(0),
    });
    lock(sessions()).insert(key.clone(), Arc::clone(&session));
    let _disconnect = Disconnect(key, Arc::clone(&session));
    let mailbox: Arc<Mailbox<ServerEvent>> = Arc::default();
    let reply = Reply::new(Arc::clone(&mailbox));
    ctx.progress(Progress {
        done: 0,
        total: 0,
        note: None,
        partial: Some(reply.clone()),
    });
    let answer = |token: u64, a: Answer| {
        if let Some(waiter) = lock(&session.waiting).remove(&token) {
            let _ = waiter.send(a);
        }
    };
    loop {
        woken.notified().await;
        let mut said = Vec::new();
        for event in session.client.drain() {
            match event {
                lsp::Event::Ready { formatting } => said.push(ServerEvent::Ready { formatting }),
                lsp::Event::Diagnostics { path, items, .. } => {
                    if let Some(file) = lock(&session.files).get(&path).cloned() {
                        let items = items
                            .into_iter()
                            .map(|d| Diagnostic {
                                line: d.line as u32,
                                at: d.position as u64,
                                severity: d.severity.min(4) as u8,
                                message: Arc::from(d.message),
                            })
                            .collect();
                        said.push(ServerEvent::Diagnostics { file, items });
                    }
                }
                lsp::Event::Completions { token, items, .. } => {
                    answer(token, Answer::Completions(items))
                }
                lsp::Event::Formatted { token, edits, .. } => {
                    answer(token, Answer::Formatted(edits))
                }
                lsp::Event::RequestError { token, message } => {
                    answer(token, Answer::Error(message))
                }
                lsp::Event::Failed(why) => return Err(Arc::from(why)),
            }
        }
        if mailbox.put(said) {
            ctx.progress(Progress {
                done: 0,
                total: 0,
                note: None,
                partial: Some(reply.clone()),
            });
        }
    }
}

/// A stable number for a file, as the server's client tells documents apart.
fn identity(path: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

/// The connected server of `file`'s project and `language`, told what the file holds now.
async fn synced(
    grants: FileGrants,
    file: Arc<str>,
    language: &str,
    text: &str,
) -> Result<(Arc<Session>, PathBuf), Arc<str>> {
    let place = Arc::clone(&file);
    let at = blocking(move |_| resolve(&grants, &file)).await?;
    let session = lock(sessions())
        .get(&(at.root, language.to_string()))
        .cloned()
        .ok_or_else(|| Arc::<str>::from(NOT_CONNECTED))?;
    lock(&session.files).insert(at.path.clone(), place);
    let revision = session.revision.fetch_add(1, Ordering::AcqRel) + 1;
    session
        .client
        .send(lsp::Command::Sync {
            path: at.path.clone(),
            language: language.to_string(),
            text: text.into(),
            identity: identity(&at.path),
            revision,
        })
        .map_err(failed)?;
    Ok((session, at.path))
}

/// Sends the request `ask` makes with its token and waits for its answer.
async fn asked(
    session: &Session,
    ask: impl FnOnce(u64) -> lsp::Command,
) -> Result<Answer, Arc<str>> {
    let token = session.token.fetch_add(1, Ordering::AcqRel) + 1;
    let (tx, rx) = tokio::sync::oneshot::channel();
    lock(&session.waiting).insert(token, tx);
    let sent = session.client.send(ask(token));
    let answer = match sent {
        Ok(()) => match tokio::time::timeout(ANSWER, rx).await {
            Ok(Ok(Answer::Error(why))) => Err(Arc::from(why)),
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => Err(Arc::from("The language server stopped")),
            Err(_) => Err(Arc::from("The language server did not answer in time")),
        },
        Err(why) => Err(Arc::from(why)),
    };
    lock(&session.waiting).remove(&token);
    answer
}

/// The work of an IDE run.
fn work(run: IdeRun, grants: FileGrants, ctx: RunCtx) -> Work {
    match run {
        IdeRun::List { dir, ignored } => Box::pin(async move {
            blocking(move |_| list(&grants, &dir, ignored))
                .await
                .map(|l| Some(Reply::new(l)))
        }),
        IdeRun::Search {
            roots,
            query,
            case,
            word,
            ignored,
        } => Box::pin(async move {
            blocking(move |cancel| search(&grants, &roots, &query, case, word, ignored, cancel))
                .await
                .map(|m| Some(Reply::new(m)))
        }),
        IdeRun::Watch { files } => Box::pin(watch(grants, files, ctx)),
        IdeRun::Tool {
            file,
            command,
            text,
        } => Box::pin(tool(grants, file, command, text)),
        IdeRun::Connect {
            file,
            language,
            command,
        } => Box::pin(connect(grants, file, language, command, ctx)),
        IdeRun::Sync {
            file,
            language,
            text,
        } => Box::pin(async move { synced(grants, file, &language, &text).await.map(|_| None) }),
        IdeRun::Complete {
            file,
            language,
            text,
            at,
        } => Box::pin(async move {
            let (session, path) = synced(grants, file, &language, &text).await?;
            match asked(&session, |token| lsp::Command::Complete {
                path,
                position: at as usize,
                token,
            })
            .await?
            {
                Answer::Completions(items) => Ok(Some(Reply::new(Completions(
                    items
                        .into_iter()
                        .map(|c| Completion {
                            label: Arc::from(c.label),
                            edits: edits(c.edits),
                        })
                        .collect(),
                )))),
                _ => Err(Arc::from("The language server answered something else")),
            }
        }),
        IdeRun::Format {
            file,
            language,
            text,
        } => Box::pin(async move {
            let (session, path) = synced(grants, file, &language, &text).await?;
            match asked(&session, |token| lsp::Command::Format { path, token }).await? {
                Answer::Formatted(list) => Ok(Some(Reply::new(Edits(edits(list))))),
                _ => Err(Arc::from("The language server answered something else")),
            }
        }),
        IdeRun::DraftSave { file, name, text } => Box::pin(async move {
            blocking(move |_| draft_save(drafts_dir()?, &file, &name, &text))
                .await
                .map(|()| None)
        }),
        IdeRun::DraftDrop { file } => Box::pin(async move {
            blocking(move |_| draft_drop(drafts_dir()?, &file))
                .await
                .map(|()| None)
        }),
        IdeRun::Drafts => Box::pin(async move {
            blocking(move |_| {
                DRAFTS
                    .get()
                    .map_or_else(|| Ok(Drafts::default()), |dir| drafts(dir))
            })
            .await
            .map(|d| Some(Reply::new(d)))
        }),
    }
}

/// One run of the IDE, ready to start.
struct Ide(IdeRun);

impl Run for Ide {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        work(self.0, engine.file_grants.clone(), ctx)
    }
}

/// The IDE's run parser, for `runs::RUNNERS`: `None` for another component's spec.
pub fn run(
    spec: &str,
    _record: Option<&str>,
    _uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(IdeRun::parse(spec)?.map(|run| Box::new(Ide(run)) as Box<dyn Run>))
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::file_grants::{Mode, Origin};

    /// A granted folder lists (folders first) and is searched, each match named as a place inside
    /// the grant; a file granted alone has its folder as its project and is no folder; an unknown
    /// grant is refused.
    #[test]
    fn a_project_lists_and_is_searched_inside_its_grant() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("src")).expect("src");
        std::fs::write(
            dir.path().join("src/main.rs"),
            "fn main() {\n    let needle = 1;\n}\n",
        )
        .expect("main");
        std::fs::write(dir.path().join("b.txt"), "Needle\n").expect("b");
        let grants = FileGrants::default();
        let root = grants
            .mint(
                dir.path(),
                Mode::ReadWrite,
                GrantScope::Folder,
                Origin::Picked,
                false,
            )
            .expect("a grant")
            .source("");
        let listing = list(&grants, &root, false).expect("a listing");
        assert_eq!(
            listing.entries,
            vec![
                Entry {
                    name: "src".into(),
                    directory: true
                },
                Entry {
                    name: "b.txt".into(),
                    directory: false
                }
            ]
        );
        let roots = vec![Arc::<str>::from(root.as_str())];
        let found = search(
            &grants,
            &roots,
            "needle",
            true,
            false,
            false,
            &AtomicBool::new(false),
        )
        .expect("a search");
        assert_eq!(found.rows.len(), 1);
        assert_eq!(
            (&*found.rows[0].file, found.rows[0].line),
            (&*place::join(&root, "src/main.rs"), 1)
        );
        let any = search(
            &grants,
            &roots,
            "needle",
            false,
            false,
            false,
            &AtomicBool::new(false),
        )
        .expect("a search");
        assert_eq!(any.rows.len(), 2);
        let file = grants
            .mint(
                &dir.path().join("b.txt"),
                Mode::ReadWrite,
                GrantScope::File,
                Origin::Picked,
                false,
            )
            .expect("a grant")
            .source("");
        let at = resolve(&grants, &file).expect("the file");
        assert!(
            at.scope.is_none() && at.root == std::fs::canonicalize(dir.path()).expect("the folder")
        );
        assert!(
            list(&grants, &file, false).is_err() && resolve(&grants, &format!("{file}/x")).is_err()
        );
        assert!(resolve(&grants, "file:00000000000000000000000000000000").is_err());
        assert!(run("{\"files\":\"list\"}", None, &|_| None).is_none());
        assert!(
            run(
                &IdeRun::List {
                    dir: root.as_str().into(),
                    ignored: false
                }
                .spec(),
                None,
                &|_| None
            )
            .is_some_and(|r| r.is_ok())
        );
    }

    /// A draft is kept by its file's place, replaced by the next one, given back by name, and
    /// dropped; what does not read as a draft is left out and left alone.
    #[test]
    fn a_draft_is_kept_replaced_given_back_and_dropped() {
        let data = tempfile::tempdir().expect("a folder");
        let dir = data.path().join(DRAFTS_DIR);
        assert_eq!(drafts(&dir).expect("no folder yet"), Drafts::default());
        let (a, b) = (
            "file:0123456789abcdef0123456789abcdef/src/main.rs",
            "file:fedcba9876543210fedcba9876543210",
        );
        draft_save(&dir, a, "main.rs", "fn main() {}").expect("kept");
        draft_save(&dir, a, "main.rs", "fn main() { \"é\" }\n").expect("replaced");
        draft_save(&dir, b, "b.txt", "two").expect("kept");
        std::fs::write(dir.join("stray.json"), "not a draft").expect("a stray file");
        std::fs::write(
            dir.join("path.json"),
            serde_json::json!({ "file": "/etc/passwd", "name": "passwd", "text": "x" }).to_string(),
        )
        .expect("a path");
        let kept = drafts(&dir).expect("the drafts");
        assert_eq!(
            kept.0,
            vec![
                Draft {
                    file: b.into(),
                    name: "b.txt".into(),
                    text: "two".into()
                },
                Draft {
                    file: a.into(),
                    name: "main.rs".into(),
                    text: "fn main() { \"é\" }\n".into()
                }
            ]
        );
        assert_ne!(draft_path(&dir, a), draft_path(&dir, b));
        draft_drop(&dir, a).expect("dropped");
        draft_drop(&dir, a).expect("none kept is no error");
        assert_eq!(drafts(&dir).expect("the drafts").0.len(), 1);
        assert!(dir.join("stray.json").exists(), "left alone");
    }
}
