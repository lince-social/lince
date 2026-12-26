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
    Completion, Completions, Diagnostic, Draft, Drafts, Edits, Entry, IdeRun, LinguaMatch,
    LinguaReport, Listing, MAX_DRAFT_BYTES, Mailbox, Match, Matches, ServerEvent, TextEdit,
    ToolOutput, lingua_token, place,
};

use super::runs::{Outcome, Run, RunCtx, Work};
use crate::bus::{Progress, Reply};

const UNKNOWN: &str = "This file grant is unknown or was withdrawn";
const OUTSIDE: &str = "The folder is outside what was granted";
const NOT_CONNECTED: &str = "Connect the installed language server first";
const ANSWER: Duration = Duration::from_secs(10);
pub const DRAFTS_DIR: &str = "ide-drafts";
const MAX_DRAFTS: usize = 64;

static DRAFTS: OnceLock<PathBuf> = OnceLock::new();

pub fn keep_drafts(dir: PathBuf) {
    let _ = DRAFTS.set(dir);
}

fn drafts_dir() -> Result<&'static Path, String> {
    DRAFTS
        .get()
        .map(PathBuf::as_path)
        .ok_or_else(|| "Recovery drafts are not kept in this run".to_string())
}

fn draft_path(dir: &Path, file: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in file.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    dir.join(format!("{h:016x}.json"))
}

fn draft_save(dir: &Path, file: &str, name: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let said = |e: std::io::Error| e.to_string();
    let mut options = std::fs::DirBuilder::new();
    #[cfg(unix)]
    options.mode(0o700);
    options.recursive(true).create(dir).map_err(said)?;
    let path = draft_path(dir, file);
    let beside = path.with_extension("tmp");
    let bytes = serde_json::json!({ "file": file, "name": name, "text": text }).to_string();
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    let mut out = options
        .write(true)
        .create(true)
        .truncate(true)
        .open(&beside)
        .map_err(said)?;
    out.write_all(bytes.as_bytes()).map_err(said)?;
    out.sync_all().map_err(said)?;
    drop(out);
    std::fs::rename(&beside, &path).map_err(said)
}

fn draft_drop(dir: &Path, file: &str) -> Result<(), String> {
    match std::fs::remove_file(draft_path(dir, file)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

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

struct At {
    root: PathBuf,
    path: PathBuf,
    scope: Option<Scope>,
}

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

fn failed(why: String) -> Arc<str> {
    Arc::from(why)
}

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

enum Answer {
    Completions(Vec<lsp::Completion>),
    Formatted(Vec<lince_editor::Edit>),
    Error(String),
}

struct Session {
    client: Client,
    waiting: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Answer>>>,
    files: Mutex<HashMap<PathBuf, Arc<str>>>,
    revision: AtomicU64,
    token: AtomicU64,
}

type Key = (PathBuf, String);

fn sessions() -> &'static Mutex<HashMap<Key, Arc<Session>>> {
    static SESSIONS: OnceLock<Mutex<HashMap<Key, Arc<Session>>>> = OnceLock::new();
    SESSIONS.get_or_init(Mutex::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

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

fn identity(path: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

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

fn inspect_lingua(text: &str, format: bool, file: bool) -> LinguaReport {
    let check = || -> Result<Option<Arc<str>>, (u32, Arc<str>)> {
        let issue = |offset: usize, message: String| {
            let line = text.get(..offset).unwrap_or(text).matches('\n').count() as u32;
            (line, Arc::from(message))
        };
        let program = lingua::parse_program(text, file)
            .map_err(|error| issue(error.offset(), error.message))?;
        nucleus::script::validate(&program.document)
            .map_err(|error| issue(program.offset + error.offset, error.message))?;
        if !format {
            return Ok(None);
        }
        let result = program
            .formatted()
            .map_err(|error| issue(program.offset, error.message))?;
        Ok((result != text).then(|| Arc::from(result)))
    };
    match check() {
        Ok(formatted) => LinguaReport {
            issue: None,
            formatted,
        },
        Err(issue) => LinguaReport {
            issue: Some(issue),
            formatted: None,
        },
    }
}

async fn lingua_record(engine: &engine::Engine, name: &str) -> Result<Arc<str>, String> {
    use super::{computed::Query, records::Computed};
    let rows = Computed::Reference { text: name.into() }
        .rows(engine)
        .await?;
    rows.first()
        .and_then(|row| row["uid"].as_str())
        .map(Arc::from)
        .ok_or_else(|| format!("Record @{name} is unavailable"))
}

async fn lingua_matches(engine: &engine::Engine, token: &str) -> Result<Vec<LinguaMatch>, String> {
    use super::{computed::Query, records::Computed};
    use lince_records::queries::Pick;
    use serde_json::json;

    let concept = token.starts_with('#');
    let text = token[1..].to_ascii_lowercase();
    let rows = if concept {
        Computed::Pick {
            what: Pick::Concepts,
            text: text.clone(),
        }
        .rows(engine)
        .await?
    } else {
        let uid_prefix = text.starts_with("r_").then_some(text.as_str());
        let ids = store::sqlx::query_scalar::<_, String>(
            "SELECT uid FROM record WHERE deleted_at IS NULL
              AND (instr(lower(slug), ?1) = 1 OR instr(lower(uid), ?2) = 1 OR instr(lower(head), ?1) > 0)
              ORDER BY CASE WHEN lower(slug) = ?1 OR lower(uid) = ?1 THEN 0
                            WHEN instr(lower(slug), ?1) = 1 OR instr(lower(uid), ?2) = 1 THEN 1
                            ELSE 2 END, head, uid LIMIT 24")
            .bind(&text).bind(uid_prefix).fetch_all(&engine.store.pool).await.map_err(|e| e.to_string())?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = ids.iter().map(|id| json!({"uid_eq":id})).collect();
        super::records::records(engine, &json!([{"any": ids}]), &["slug"]).await?
    };
    let mut out = Vec::new();
    for row in rows {
        let (name, label) = if concept {
            let Some(name) = row["name"].as_str() else {
                continue;
            };
            let reference = format!("#{name}");
            if lingua_token(&reference, false) {
                (reference, String::new())
            } else if let Some(uid) = row["uid"].as_str() {
                (format!("#{uid}"), name.to_owned())
            } else {
                continue;
            }
        } else {
            let Some(uid) = row["uid"].as_str() else {
                continue;
            };
            let slug = row["slug"]
                .as_str()
                .filter(|s| lingua_token(&format!("@{s}"), false));
            let key = if text.starts_with("r_") && uid.to_ascii_lowercase().starts_with(&text) {
                uid
            } else {
                slug.unwrap_or(uid)
            };
            (
                format!("@{key}"),
                row["head"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(64)
                    .collect(),
            )
        };
        if !lingua_token(&name, false) {
            continue;
        }
        let label = if label.is_empty() || label == name[1..] {
            name.clone()
        } else {
            format!("{name} · {label}")
        };
        out.push(LinguaMatch {
            label: label.into(),
            token: name.into(),
        });
    }
    out.sort_by_key(|m| {
        let key = m.token[1..].to_ascii_lowercase();
        (key != text, !key.starts_with(&text))
    });
    out.truncate(10);
    Ok(out)
}

fn work(run: IdeRun, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
    let grants = engine.file_grants.clone();
    match run {
        IdeRun::LinguaLookup { token, open } => Box::pin(async move {
            let result = if open {
                Reply::new(lingua_record(&engine, &token[1..]).await?)
            } else {
                Reply::new(lingua_matches(&engine, &token).await?)
            };
            Ok(Some(result))
        }),
        IdeRun::Lingua { text, format, file } => Box::pin(async move {
            blocking(move |_| Ok(inspect_lingua(&text, format, file)))
                .await
                .map(|report| Some(Reply::new(report)))
        }),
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
            blocking(move |_| DRAFTS.get().map_or(Ok(()), |dir| draft_drop(dir, &file)))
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

struct Ide(IdeRun);

impl Run for Ide {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        work(self.0, engine, ctx)
    }
}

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

    use lince_components::editor::{self, DocStore, Syntax};
    use lince_content::bus::{Body, Envelope, FieldCatalogue, Patch, Receipt, Request, Value};
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::rows::Role;
    use lince_content::vocab::Lod;
    use lince_files::{
        command,
        runs::{CommandLanguage, CommandSettings, FilesRun},
    };
    use std::rc::Rc;

    fn command_workspace() -> (StageDouble, Rc<DocStore>) {
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1280.0, 960.0]);
        d.w().schema = FieldCatalogue::new(&[("head", 1), ("body", 2), ("slug", 3), ("kind", 4)]);
        d.w().store_patch(&Patch {
            record: 7,
            field: 4,
            rev: 1,
            value: Value::Text("command".into()),
        });
        d.w().store_patch(&Patch {
            record: 7,
            field: 2,
            rev: 1,
            value: Value::Text("print(1);".into()),
        });
        let docs = Rc::new(DocStore::default());
        let installed = docs.clone();
        d.w()
            .set_ext(Rc::new(lince_component_hosts::CommandSource(Rc::new(
                move |w, parent, uid, height, raw| {
                    lince_ide::command::tools(w, parent, uid, &installed, height, raw)
                },
            ))));
        (d, docs)
    }

    fn request_id(d: &StageDouble, tool: &str) -> u64 {
        d.c.w
            .store
            .out
            .iter()
            .rev()
            .find_map(|request| match request {
                Request::Run { id, spec, .. } if spec.contains(tool) => Some(*id),
                _ => None,
            })
            .unwrap()
    }

    fn answer(d: &mut StageDouble, tool: &str, result: Reply) {
        let id = request_id(d, tool);
        d.c.bus.push_back(Envelope {
            stamp: id,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(result)),
            }),
        });
        d.pump();
    }

    fn select_lingua(d: &mut StageDouble) {
        answer(
            d,
            "command-language",
            Reply::new(CommandSettings {
                language: CommandLanguage::Lingua,
                managed: true,
            }),
        );
        d.click(Role::Button, "Code editor").unwrap();
        d.pump();
    }

    #[test]
    fn command_runs_the_current_code_view_and_restores_the_plain_field() {
        use lince_content::bus::Progress;
        use lince_files::runs::{CommandRunInfo, Mailbox};
        use std::sync::Arc;

        let (mut d, docs) = command_workspace();
        d.w().add_item(
            1,
            "Command",
            command::command(Rc::default(), command::CommandDef::new(Some(7), 12)),
        );
        d.place(1, [0.0, 0.0], command::SIZE, Lod::Live);
        d.pump();
        d.attach();
        d.click(Role::Button, "Run").unwrap();
        assert!(
            !d.c.w
                .store
                .out
                .iter()
                .any(|r| matches!(r, Request::Run { spec, .. } if spec.contains("command-start")))
        );
        select_lingua(&mut d);
        let doc = docs.body(d.w(), 7, 2, Syntax::Lingua);
        assert!(doc.borrow().view_node(1).is_some());
        editor::replace(d.w(), &doc, 1, 6..7, "42");
        d.pump();
        d.click(Role::Button, "Run").unwrap();
        let script = d.c.w.store.out.iter().find_map(|request| match request {
            Request::Run {
                record: Some(7),
                spec,
                ..
            } => match FilesRun::parse(spec)? {
                Ok(FilesRun::CommandStart { script, .. }) => Some(script),
                _ => None,
            },
            _ => None,
        });
        assert_eq!(script.as_deref(), Some("print(42);"));
        let mut run = CommandRunInfo {
            id: "run_1".into(),
            script: script.unwrap(),
            cwd: "~".into(),
            started_ms: 10,
            finished_ms: None,
            exit_code: None,
            error: None,
        };
        answer(&mut d, "command-start", Reply::new(run.clone()));
        let status = d.find(Role::Label, "Command status").unwrap();
        assert_eq!(
            d.c.w.text_of(status).as_deref(),
            Some("Running on this machine")
        );
        run.finished_ms = Some(30);
        run.exit_code = Some(0);
        let history = Arc::new(Mailbox::default());
        history.put([vec![run]]);
        let id = request_id(&d, "command-history");
        d.c.bus.push_back(Envelope {
            stamp: id,
            body: Body::Progress {
                id,
                progress: Progress {
                    partial: Some(Reply::new(history)),
                    ..Default::default()
                },
            },
        });
        d.pump();
        assert_eq!(d.c.w.text_of(status).as_deref(), Some("Exit 0"));
        d.click(Role::Button, "Plain editor").unwrap();
        d.pump();
        let field = d.find(Role::TextInput, "Command script").unwrap();
        assert_eq!(d.w().field_text(field), Some("print(42);"));
    }

    #[test]
    fn command_record_keeps_edits_and_cancels_lookups_when_reopening_the_description() {
        use lince_content::reactive::RtExt;
        use lince_content::text::keys::keysym;
        use lince_content::vocab::Mods;
        use lince_records::description::{DescDef, Mode, description};

        let (mut d, docs) = command_workspace();
        d.w().add_item(
            1,
            "Record",
            Rc::new(|w, _, parent| {
                let mode = w.signal(Mode::Raw);
                description(
                    w,
                    parent,
                    DescDef {
                        record: 7,
                        editable: true,
                        editor_h: 240.0,
                        save_state: false,
                    },
                    mode,
                );
            }),
        );
        d.place(1, [0.0, 0.0], [1024.0, 800.0], Lod::Live);
        d.pump();
        d.attach();
        select_lingua(&mut d);
        let doc = docs.body(d.w(), 7, 2, Syntax::Lingua);
        let view = doc.borrow().view_node(1).unwrap();
        d.w().set_focus(Some(view));
        editor::replace(d.w(), &doc, 1, 0..9, "print(@ap");
        d.pump();
        d.press_key(keysym::SPACE, Mods(Mods::CTRL));
        d.click(Role::Tab, "Pretty").unwrap();
        d.pump();
        answer(
            &mut d,
            "lingua-lookup",
            Reply::new(vec![LinguaMatch {
                label: "@apples".into(),
                token: "@apples".into(),
            }]),
        );
        assert!(d.find(Role::Button, "@apples").is_none());
        d.click(Role::Tab, "Side by side").unwrap();
        d.pump();
        let field = d.find(Role::TextInput, "Description").unwrap();
        assert_eq!(d.w().field_text(field), Some("print(@ap"));
        d.click(Role::Button, "Code editor").unwrap();
        d.pump();
        editor::undo(d.w(), &doc, 1, false);
        d.pump();
        assert_eq!(doc.borrow().text(), "print(1);");
        assert!(
            !d.c.w
                .store
                .out
                .iter()
                .any(|r| matches!(r, Request::Run {spec, ..} if spec.contains("command-start")))
        );
    }

    #[tokio::test]
    async fn lingua_completion_and_links_use_the_open_database() {
        use engine::{Engine, actions::Action};
        let engine = Engine::open_memory().await.unwrap();
        let mut uids = Vec::new();
        for (head, slug) in [
            ("Apple inventory", Some("fresh-fruit")),
            ("Apple count", None),
        ] {
            let record = engine
                .act(
                    Action::CreateRecord {
                        slug: slug.map(String::from),
                        kind: nucleus::RecordKind::Plain,
                        head: head.into(),
                        body: "private body".into(),
                        quantity: 0.0,
                    },
                    None,
                )
                .await
                .unwrap();
            uids.push(record.created.unwrap());
        }
        store::concepts::create(&engine.store.pool, "orchard", &[])
            .await
            .unwrap();
        let french = store::concepts::create(&engine.store.pool, "fruit mûr", &[])
            .await
            .unwrap();
        let names = lingua_matches(&engine, "#fruit").await.unwrap();
        assert!(
            names
                .iter()
                .any(|m| m.label.contains("fruit mûr") && *m.token == format!("#{french}"))
        );
        let found = lingua_matches(&engine, "@fre").await.unwrap();
        assert_eq!(&*found[0].token, "@fresh-fruit");
        assert!(found[0].label.contains("Apple inventory"));
        let title = lingua_matches(&engine, "@APPLE").await.unwrap();
        assert!(title.iter().any(|m| *m.token == format!("@{}", uids[1])));
        assert!(title.iter().all(|m| !m.label.contains("private body")));
        let concept = lingua_matches(&engine, "#orc").await.unwrap();
        assert!(concept.iter().any(|m| &*m.token == "#orchard"));
        assert_eq!(
            &*lingua_record(&engine, "fresh-fruit").await.unwrap(),
            uids[0]
        );
        assert_eq!(&*lingua_record(&engine, &uids[1]).await.unwrap(), uids[1]);
        assert!(lingua_record(&engine, "not-here").await.is_err());
    }

    #[test]
    fn lingua_checks_wrap_only_the_program_and_never_read_its_database() {
        let script = "print( quantity(@missing) );\n";
        let file =
            "Script (@script: 0, is #command) {\n~~~lingua\nprint( quantity(@missing) );\n~~~\n}\n";
        let body = inspect_lingua(script, true, false);
        assert!(body.issue.is_none(), "{body:?}");
        let formatted = body.formatted.unwrap();
        let wrapped = inspect_lingua(file, true, true);
        assert_eq!(
            wrapped.formatted.unwrap().as_ref(),
            file.replace(script, &formatted)
        );
        let broken = inspect_lingua(&file.replace(script, "print(;\n"), true, true);
        assert!(broken.formatted.is_none());
        assert!(broken.issue.unwrap().0 >= 2);
        let broken = file.replace(script, "print(1);\noops\n");
        assert_eq!(inspect_lingua(&broken, false, true).issue.unwrap().0, 3);
        let compact = file.replace("~~~lingua", "~~~lingua no-eol");
        let wrapped = inspect_lingua(&compact, true, true);
        assert_eq!(
            wrapped.formatted.unwrap().as_ref(),
            compact.replace(script, &formatted)
        );
        let lesson = file
            .replace(", is #command", "")
            .replace(script, "print(;\n");
        assert!(inspect_lingua(&lesson, false, true).issue.is_none());
    }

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
