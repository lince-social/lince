//! The runs the Files components start (`World::run`, Content's C-122): work on files and saved
//! Commands that runs off the interaction threads, answered with data. The contract with the
//! Program's adapter, typed, with one source of truth: a component starts a run with
//! [`FilesRun::spec`]; the adapter (`crates/interface/src/adapter/files.rs`) reads the spec with
//! [`FilesRun::parse`], does the work and answers with the reply type named at each run, which
//! the component reads with `Reply::get`.
//!
//! **No component names a path** (`05u` #40). A place is a grant's source — `file:<token>`, the
//! folder the user picked or dropped — followed by `/` and a path inside it ([`place`]). The
//! adapter resolves it inside the grant and refuses what leaves it.
//!
//! **A run that follows something** (a folder watched, a Command's history, a run's output)
//! stays under way until it is stopped or forgotten. What it has to say arrives in a mailbox —
//! [`Mailbox`], the run's partial result, one shared value for the run's life — because progress
//! is latest-only: a report replaces the one before it, and nothing put in the mailbox is lost
//! that way. The component empties it whenever the run's state changes.

use serde_json::{Value as J, json};
use std::sync::{Arc, Mutex, PoisonError};

/// Places inside granted folders, as text: `file:<token>` and `file:<token>/<path>`.
pub mod place {
    use std::sync::Arc;

    /// The grant a place lies in: `file:<token>`.
    pub fn root_of(place: &str) -> &str {
        match place.strip_prefix("file:").and_then(|rest| rest.find('/')) {
            Some(i) => &place[..5 + i],
            None => place,
        }
    }

    /// The path of a place inside its grant; empty for the granted folder itself.
    pub fn rel_of(place: &str) -> &str {
        let root = root_of(place);
        place[root.len()..].trim_start_matches('/')
    }

    /// The last name of a place; empty for the granted folder itself.
    pub fn name_of(place: &str) -> &str {
        rel_of(place).rsplit('/').next().unwrap_or("")
    }

    /// The folder a place lies in; `None` for the granted folder itself.
    pub fn parent_of(place: &str) -> Option<&str> {
        let rel = rel_of(place);
        if rel.is_empty() {
            return None;
        }
        Some(match place.rfind('/') {
            Some(i) if i >= root_of(place).len() => &place[..i],
            _ => root_of(place),
        })
    }

    /// `name` (or a path of names) inside folder `dir`.
    pub fn join(dir: &str, name: &str) -> Arc<str> {
        if name.is_empty() {
            Arc::from(dir)
        } else {
            Arc::from(format!("{dir}/{name}"))
        }
    }

    /// Whether `inner` is `outer` or lies under it.
    pub fn within(inner: &str, outer: &str) -> bool {
        inner == outer
            || (inner.len() > outer.len()
                && inner.starts_with(outer)
                && inner.as_bytes()[outer.len()] == b'/')
    }

    /// One name of a file or folder: not empty, no separator, not `.` or `..`, at most 255 bytes.
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 255
            && !name.contains(['/', '\0'])
            && name != "."
            && name != ".."
    }

    /// A path of names inside a folder (`notes/todo.txt`), at most 4,096 bytes.
    pub fn valid_rel(rel: &str) -> bool {
        !rel.is_empty() && rel.len() <= 4096 && rel.split('/').all(valid_name)
    }

    /// Whether `text` is a grant's source or a place inside one.
    pub fn is_place(text: &str) -> bool {
        let root = root_of(text);
        let token = root.strip_prefix("file:").unwrap_or("");
        token.len() == 32
            && token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && (text.len() == root.len() || valid_rel(rel_of(text)))
    }
}

/// A change of files the user asks for (FE20–FE27). Each ends with an [`OpDone`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOp {
    /// A new, empty file `name` in folder `dir`; refused if anything has that name.
    NewFile { dir: Arc<str>, name: Arc<str> },
    /// A new folder `name` in folder `dir`.
    NewFolder { dir: Arc<str>, name: Arc<str> },
    /// `entry` moved to `to` (a rename when both lie in one folder); never over another entry.
    Move { entry: Arc<str>, to: Arc<str> },
    /// `entry` moved into its grant's `.lince-trash` folder.
    Trash { entry: Arc<str> },
    /// What a [`Ticket`] names, moved back to where it was.
    Restore { ticket: Ticket },
}

/// Where a deleted entry went, for "Undo delete": its grant, the path it had and the path it
/// has inside the grant's `.lince-trash`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub root: Arc<str>,
    pub original: Arc<str>,
    pub stored: Arc<str>,
}

/// A run of the Files components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesRun {
    /// The entries of folder `dir` (FE30): at most 20,000, folders first, then by name; without
    /// `ignored`, what `.gitignore` names, `.git` and `.lince-trash` are left out. Its partial
    /// result and its reply are a [`Listing`]: a large folder shows as it is read.
    List { dir: Arc<str>, ignored: bool },
    /// The entries under `roots` whose path contains `query`, ignoring case (FE40): at most 1,000
    /// of 100,000 visited, at most 64 folders deep. It ends with a [`Found`].
    Search {
        roots: Vec<Arc<str>>,
        query: Arc<str>,
        ignored: bool,
    },
    /// One change of files. It ends with an [`OpDone`], or fails with the refusal.
    Op(FileOp),
    /// Follows changes on disk in `dirs` (FE50), each folder itself, not what lies under it, for
    /// as long as the run is under way. Its partial result is a [`Mailbox`] of [`Change`].
    Watch { dirs: Vec<Arc<str>> },
    /// Starts the saved Command the run is about (its Record) with this script, in this working
    /// directory of this machine (CC20). It ends with the new run's [`CommandRunInfo`], at once:
    /// the Command goes on by itself, whatever becomes of what started it.
    CommandStart { script: Arc<str>, cwd: Arc<str> },
    /// Asks run `run` of the Command to end (CC22).
    CommandStop { run: Arc<str> },
    /// Sends `text` to run `run` of the Command as typed input (a paste into its output while it
    /// runs). It ends at once; it fails when the run has finished.
    CommandInput { run: Arc<str>, text: Arc<str> },
    /// Follows the Command's retained runs, newest first (CC30), for as long as the run is under
    /// way. Its partial result is a [`Mailbox`] of whole histories (`Vec<CommandRunInfo>`): the
    /// newest one is what holds.
    CommandHistory,
    /// Reads back the output of run `run` of the Command (CC32): its partial result is an
    /// [`OutputView`] — the run's screen, which the adapter writes into from the run's journal, and
    /// the [`Playback`] the component steers the reading with ("From start", "Next output", "Follow
    /// latest"). It starts following: the whole journal, then what a run under way adds. Its
    /// progress note says how the reading stands. It goes on until it is stopped or forgotten, so
    /// a finished run's output can be read again from its start.
    CommandOutput { run: Arc<str> },
    /// A new Command Record titled `head` (CC5). It ends with a [`Created`].
    CommandNew { head: Arc<str> },
    /// Opens the PDF or EPUB at `source` (a granted file, a place inside a granted folder, or an
    /// address the backend fetches) and says what it is (DV10). It ends with a [`DocInfo`].
    DocInfo { source: Arc<str> },
    /// The size of section `section` (a PDF's page, an EPUB's chapter, from 0) laid out `width`
    /// pixels wide, 128 to 2,048 (DV11). It ends with a [`DocLayout`].
    DocLayout {
        source: Arc<str>,
        section: u32,
        width: u32,
    },
}

/// What a document is ([`FilesRun::DocInfo`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocInfo {
    pub title: Arc<str>,
    /// Its pages (a PDF) or chapters (an EPUB).
    pub sections: u32,
    pub pdf: bool,
}

/// A section's size in pixels at the width it was laid out ([`FilesRun::DocLayout`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocLayout {
    pub section: u32,
    pub width: u32,
    pub height: u32,
}

/// A document's pages reach the screen as pictures (DV12): strips the width of the section and
/// [`doc::TILE_HEIGHT`] pixels tall, each fetched as a picture source the adapter answers with
/// the strip's PNG.
pub mod doc {
    /// A strip's height in pixels; each overlaps the next by [`TILE_OVERLAP`].
    pub const TILE_HEIGHT: u32 = 512;
    pub const TILE_OVERLAP: u32 = 2;
    /// The widths a section can be laid out at.
    pub const MIN_WIDTH: u32 = 128;
    pub const MAX_WIDTH: u32 = 2048;
    /// The most bytes a strip's picture brings.
    pub const MAX_TILE_BYTES: u64 = 64 << 20;
    const PREFIX: &str = "doc-tile:";

    /// The picture source of strip `index` of section `section` of the document at `source`,
    /// laid out `width` pixels wide.
    pub fn tile_source(source: &str, section: u32, width: u32, index: u32) -> String {
        format!("{PREFIX}{section}:{width}:{index}:{source}")
    }

    /// What a picture source names, when it is a strip's: (section, width, index, document).
    pub fn parse_tile(text: &str) -> Option<(u32, u32, u32, &str)> {
        let mut parts = text.strip_prefix(PREFIX)?.splitn(4, ':');
        let (section, width, index) = (
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        Some((section, width, index, parts.next()?))
    }
}

/// One run of a saved Command, as its journal has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRunInfo {
    pub id: Arc<str>,
    /// The script as it was started, and the working directory it resolved to.
    pub script: Arc<str>,
    pub cwd: Arc<str>,
    /// In ms since 1970.
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub exit_code: Option<u32>,
    /// What went wrong, or how it was interrupted.
    pub error: Option<Arc<str>>,
}

/// The Record a run made ([`FilesRun::CommandNew`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Created(pub lince_content::bus::RecordId);

fn text(v: &J, key: &str) -> Result<Arc<str>, String> {
    v.get(key)
        .and_then(J::as_str)
        .map(Arc::from)
        .ok_or_else(|| format!("the run names no {key}"))
}

fn texts(v: &J, key: &str) -> Result<Vec<Arc<str>>, String> {
    let list = v
        .get(key)
        .and_then(J::as_array)
        .ok_or_else(|| format!("the run names no {key}"))?;
    list.iter()
        .map(|x| {
            x.as_str()
                .map(Arc::from)
                .ok_or_else(|| format!("{key} must be text"))
        })
        .collect()
}

fn number(v: &J, key: &str) -> Result<u32, String> {
    v.get(key)
        .and_then(J::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("the run names no {key}"))
}

fn flag(v: &J, key: &str) -> bool {
    v.get(key).and_then(J::as_bool).unwrap_or(false)
}

impl FileOp {
    fn json(&self) -> J {
        match self {
            FileOp::NewFile { dir, name } => {
                json!({ "files": "op", "op": "new-file", "dir": &**dir, "name": &**name })
            }
            FileOp::NewFolder { dir, name } => {
                json!({ "files": "op", "op": "new-folder", "dir": &**dir, "name": &**name })
            }
            FileOp::Move { entry, to } => {
                json!({ "files": "op", "op": "move", "entry": &**entry, "to": &**to })
            }
            FileOp::Trash { entry } => json!({ "files": "op", "op": "trash", "entry": &**entry }),
            FileOp::Restore { ticket } => {
                json!({ "files": "op", "op": "restore", "root": &*ticket.root, "original": &*ticket.original, "stored": &*ticket.stored })
            }
        }
    }

    fn parse(v: &J) -> Result<FileOp, String> {
        Ok(match v.get("op").and_then(J::as_str) {
            Some("new-file") => FileOp::NewFile {
                dir: text(v, "dir")?,
                name: text(v, "name")?,
            },
            Some("new-folder") => FileOp::NewFolder {
                dir: text(v, "dir")?,
                name: text(v, "name")?,
            },
            Some("move") => FileOp::Move {
                entry: text(v, "entry")?,
                to: text(v, "to")?,
            },
            Some("trash") => FileOp::Trash {
                entry: text(v, "entry")?,
            },
            Some("restore") => FileOp::Restore {
                ticket: Ticket {
                    root: text(v, "root")?,
                    original: text(v, "original")?,
                    stored: text(v, "stored")?,
                },
            },
            _ => return Err("this change of files is not one the Program knows".into()),
        })
    }
}

impl FilesRun {
    /// The run's request as text (`World::run`'s `spec`).
    pub fn spec(&self) -> String {
        let list = |v: &[Arc<str>]| J::Array(v.iter().map(|s| J::String(s.to_string())).collect());
        match self {
            FilesRun::List { dir, ignored } => json!({ "files": "list", "dir": &**dir, "ignored": ignored }),
            FilesRun::Search { roots, query, ignored } => json!({ "files": "search", "roots": list(roots), "query": &**query, "ignored": ignored }),
            FilesRun::Op(op) => op.json(),
            FilesRun::Watch { dirs } => json!({ "files": "watch", "dirs": list(dirs) }),
            FilesRun::CommandStart { script, cwd } => json!({ "files": "command-start", "script": &**script, "cwd": &**cwd }),
            FilesRun::CommandStop { run } => json!({ "files": "command-stop", "run": &**run }),
            FilesRun::CommandInput { run, text } => json!({ "files": "command-input", "run": &**run, "text": &**text }),
            FilesRun::CommandHistory => json!({ "files": "command-history" }),
            FilesRun::CommandOutput { run } => json!({ "files": "command-output", "run": &**run }),
            FilesRun::CommandNew { head } => json!({ "files": "command-new", "head": &**head }),
            FilesRun::DocInfo { source } => json!({ "files": "doc-info", "source": &**source }),
            FilesRun::DocLayout { source, section, width } => json!({ "files": "doc-layout", "source": &**source, "section": section, "width": width }),
        }
        .to_string()
    }

    /// The run a spec asks for: `None` when the spec is not one of the Files components', else the run
    /// or why it does not read.
    pub fn parse(spec: &str) -> Option<Result<FilesRun, String>> {
        let v: J = serde_json::from_str(spec).ok()?;
        let kind = v.get("files")?.as_str()?.to_string();
        Some((|| {
            Ok(match kind.as_str() {
                "list" => FilesRun::List {
                    dir: text(&v, "dir")?,
                    ignored: flag(&v, "ignored"),
                },
                "search" => FilesRun::Search {
                    roots: texts(&v, "roots")?,
                    query: text(&v, "query")?,
                    ignored: flag(&v, "ignored"),
                },
                "op" => FilesRun::Op(FileOp::parse(&v)?),
                "watch" => FilesRun::Watch {
                    dirs: texts(&v, "dirs")?,
                },
                "command-start" => FilesRun::CommandStart {
                    script: text(&v, "script")?,
                    cwd: text(&v, "cwd")?,
                },
                "command-stop" => FilesRun::CommandStop {
                    run: text(&v, "run")?,
                },
                "command-input" => FilesRun::CommandInput {
                    run: text(&v, "run")?,
                    text: text(&v, "text")?,
                },
                "command-history" => FilesRun::CommandHistory,
                "command-output" => FilesRun::CommandOutput {
                    run: text(&v, "run")?,
                },
                "command-new" => FilesRun::CommandNew {
                    head: text(&v, "head")?,
                },
                "doc-info" => FilesRun::DocInfo {
                    source: text(&v, "source")?,
                },
                "doc-layout" => FilesRun::DocLayout {
                    source: text(&v, "source")?,
                    section: number(&v, "section")?,
                    width: number(&v, "width")?,
                },
                _ => return Err("this run is not one the Files components know".to_string()),
            })
        })())
    }
}

impl FilesRun {
    /// Whether the run is about a saved Command: it is started on the Command's Record.
    pub fn of_command(&self) -> bool {
        matches!(
            self,
            FilesRun::CommandStart { .. }
                | FilesRun::CommandStop { .. }
                | FilesRun::CommandInput { .. }
                | FilesRun::CommandHistory
                | FilesRun::CommandOutput { .. }
        )
    }
}

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    pub directory: bool,
    /// A link (its target decides whether it lists as a folder).
    pub link: bool,
    /// A file's size in bytes.
    pub size: u64,
    /// When it last changed, in ms since 1970; 0 when unknown.
    pub modified_ms: i64,
}

/// A folder's entries ([`FilesRun::List`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// The folder holds more than the 20,000 entries listed.
    pub truncated: bool,
}

/// An entry a search found: the root it lies in (an index of the search's `roots`) and its path
/// inside that root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundEntry {
    pub root: u32,
    pub path: Arc<str>,
    pub directory: bool,
    pub link: bool,
}

/// What a search found ([`FilesRun::Search`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub entries: Vec<FoundEntry>,
    /// The search stopped at its limit: there may be more.
    pub truncated: bool,
}

/// What a change of files did ([`FilesRun::Op`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpDone {
    /// The new file's or folder's place.
    Created {
        place: Arc<str>,
    },
    Moved {
        from: Arc<str>,
        to: Arc<str>,
    },
    Trashed {
        ticket: Ticket,
    },
    /// The place the entry is back at.
    Restored {
        place: Arc<str>,
    },
}

/// What a watch saw ([`FilesRun::Watch`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Something in this watched folder changed: list it again.
    Folder(Arc<str>),
    /// Changes were missed, or too many came at once: list every folder again.
    Rescan,
    /// Watching is not available for some folders (why): "Refresh" still lists them.
    Unavailable(Arc<str>),
}

/// What a run that follows something has to say, in order: its partial result, one shared value
/// for the run's life. The adapter puts, the component takes; nothing is lost when a progress report
/// replaces the one before it.
pub struct Mailbox<T>(Mutex<Vec<T>>);

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox(Mutex::new(Vec::new()))
    }
}

impl<T> std::fmt::Debug for Mailbox<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailbox")
            .field("waiting", &self.0.lock().map(|v| v.len()).unwrap_or(0))
            .finish()
    }
}

impl<T> Mailbox<T> {
    /// Adds what the run has to say. True when the mailbox was empty: the component is told then.
    pub fn put(&self, items: impl IntoIterator<Item = T>) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let was_empty = held.is_empty();
        held.extend(items);
        was_empty && !held.is_empty()
    }

    /// Everything said since the last take, in order.
    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What the user asks of a run's output being read back (the terminal's run view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// "From start": an empty screen and the journal's first page; the reading stops following.
    Start,
    /// "Next output": the journal's next page; the reading stops following.
    Next,
    /// "Follow latest": everything the journal holds, then what the run adds.
    Follow,
}

/// What wakes the reader of an output when the user asked something.
type AskWaker = Box<dyn Fn() + Send + Sync>;

/// How the user steers the reading of a run's output: the component asks, the adapter's reader takes
/// what was asked, in order, and is woken for it. One shared value for the run's life, as a
/// [`Mailbox`] is, in the other direction.
#[derive(Default)]
pub struct Playback {
    asked: Mutex<Vec<Ask>>,
    waker: Mutex<Option<AskWaker>>,
}

impl std::fmt::Debug for Playback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Playback")
            .field("asked", &self.asked.lock().map(|a| a.len()).unwrap_or(0))
            .finish()
    }
}

impl Playback {
    /// The component's side: asks, and wakes the reader.
    pub fn ask(&self, ask: Ask) {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ask);
        if let Some(wake) = &*self.waker.lock().unwrap_or_else(PoisonError::into_inner) {
            wake();
        }
    }

    /// The reader's side: everything asked since the last take, in order.
    pub fn take(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Whether something was asked and not taken yet.
    pub fn waiting(&self) -> bool {
        !self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// The reader's side: what wakes it when the component asks. It must not block.
    pub fn on_ask(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(wake));
    }
}

/// A run's output as its reader gives it ([`FilesRun::CommandOutput`]): the screen it writes
/// into and the playback that steers it. Two views are equal when they are the same reading.
#[derive(Clone)]
pub struct OutputView {
    pub screen: Arc<lince_content::term::TermShared>,
    pub playback: Arc<Playback>,
}

impl std::fmt::Debug for OutputView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputView")
            .field("playback", &self.playback)
            .finish_non_exhaustive()
    }
}

impl PartialEq for OutputView {
    fn eq(&self, other: &OutputView) -> bool {
        Arc::ptr_eq(&self.screen, &other.screen) && Arc::ptr_eq(&self.playback, &other.playback)
    }
}

/// How a reading stands, as its progress note says it.
pub const OUTPUT_LOADING: &str = "Loading saved terminal output…";
pub const OUTPUT_FOLLOWING: &str = "Following output · click the terminal to type";
pub const OUTPUT_PAUSED: &str = "Saved output · Next output advances through the full run";
pub const OUTPUT_END: &str = "End of saved output · read-only";

/// The mailbox of a run's state, when its newest progress carries one of `T`.
pub fn mailbox<T: Send + 'static>(state: &lince_content::runs::RunState) -> Option<&Mailbox<T>> {
    state
        .progress()
        .and_then(|p| p.partial.as_ref())
        .and_then(|r| r.get::<Arc<Mailbox<T>>>())
        .map(|m| &**m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_round_trips() {
        let ticket = Ticket {
            root: "file:0123456789abcdef0123456789abcdef".into(),
            original: "notes/a.txt".into(),
            stored: ".lince-trash/1-2-3/item".into(),
        };
        let all = [
            FilesRun::List {
                dir: "file:0123456789abcdef0123456789abcdef/src".into(),
                ignored: true,
            },
            FilesRun::Search {
                roots: vec!["file:0123456789abcdef0123456789abcdef".into()],
                query: "main \"x\"".into(),
                ignored: false,
            },
            FilesRun::Op(FileOp::NewFile {
                dir: "file:0123456789abcdef0123456789abcdef".into(),
                name: "a b.txt".into(),
            }),
            FilesRun::Op(FileOp::NewFolder {
                dir: "file:0123456789abcdef0123456789abcdef".into(),
                name: "docs".into(),
            }),
            FilesRun::Op(FileOp::Move {
                entry: "file:0123456789abcdef0123456789abcdef/a".into(),
                to: "file:0123456789abcdef0123456789abcdef/b".into(),
            }),
            FilesRun::Op(FileOp::Trash {
                entry: "file:0123456789abcdef0123456789abcdef/a".into(),
            }),
            FilesRun::Op(FileOp::Restore { ticket }),
            FilesRun::Watch {
                dirs: vec![
                    "file:0123456789abcdef0123456789abcdef".into(),
                    "file:0123456789abcdef0123456789abcdef/src".into(),
                ],
            },
            FilesRun::CommandStart {
                script: "echo \"hi\"\nls".into(),
                cwd: "~".into(),
            },
            FilesRun::CommandStop {
                run: "run_1".into(),
            },
            FilesRun::CommandInput {
                run: "run_1".into(),
                text: "yes\r\"q\"\r".into(),
            },
            FilesRun::CommandHistory,
            FilesRun::CommandOutput {
                run: "run_1".into(),
            },
            FilesRun::CommandNew {
                head: "Backup".into(),
            },
            FilesRun::DocInfo {
                source: "file:0123456789abcdef0123456789abcdef/book.pdf".into(),
            },
            FilesRun::DocLayout {
                source: "https://example.org/a:b.pdf".into(),
                section: 7,
                width: 1024,
            },
        ];
        for run in all {
            assert_eq!(
                FilesRun::parse(&run.spec()),
                Some(Ok(run.clone())),
                "{}",
                run.spec()
            );
        }
        assert_eq!(
            FilesRun::parse(r#"{"life":"simulate"}"#),
            None,
            "another component's run"
        );
        assert!(
            matches!(FilesRun::parse(r#"{"files":"list"}"#), Some(Err(_))),
            "a run of ours that does not read"
        );
    }

    #[test]
    fn places_name_a_grant_and_a_path_inside_it() {
        let root = "file:0123456789abcdef0123456789abcdef";
        let inner = place::join(root, "src/main.rs");
        assert_eq!(
            (
                place::root_of(&inner),
                place::rel_of(&inner),
                place::name_of(&inner)
            ),
            (root, "src/main.rs", "main.rs")
        );
        assert_eq!(
            place::parent_of(&inner),
            Some("file:0123456789abcdef0123456789abcdef/src")
        );
        assert_eq!(
            place::parent_of("file:0123456789abcdef0123456789abcdef/src"),
            Some(root)
        );
        assert_eq!(place::parent_of(root), None);
        assert_eq!((place::rel_of(root), place::name_of(root)), ("", ""));
        assert!(
            place::within(&inner, root)
                && place::within(root, root)
                && !place::within(root, &inner)
        );
        assert!(!place::within(
            "file:0123456789abcdef0123456789abcdef/srcs",
            "file:0123456789abcdef0123456789abcdef/src"
        ));
        assert!(
            place::valid_name("a b.txt")
                && !place::valid_name("a/b")
                && !place::valid_name("..")
                && !place::valid_name("")
        );
        assert!(
            place::valid_rel("a/b.txt")
                && !place::valid_rel("a//b")
                && !place::valid_rel("../b")
                && !place::valid_rel("/a")
        );
        assert!(
            place::is_place(root)
                && place::is_place(&inner)
                && !place::is_place("/etc/passwd")
                && !place::is_place("file:xyz/a")
        );
    }

    #[test]
    fn a_strips_picture_source_round_trips() {
        let source = doc::tile_source("file:0123456789abcdef0123456789abcdef/a:b.pdf", 3, 1024, 7);
        assert_eq!(
            doc::parse_tile(&source),
            Some((3, 1024, 7, "file:0123456789abcdef0123456789abcdef/a:b.pdf"))
        );
        assert_eq!(doc::parse_tile("files/a.png"), None);
        assert_eq!(doc::parse_tile("doc-tile:1:2"), None);
    }

    #[test]
    fn a_mailbox_keeps_everything_in_order() {
        let m: Mailbox<u32> = Mailbox::default();
        assert!(m.put([1, 2]), "the first report tells the component");
        assert!(!m.put([3]), "more while it waits does not");
        assert_eq!(m.take(), [1, 2, 3]);
        assert!(m.take().is_empty());
        assert!(!m.put([]), "nothing said");
    }
}
