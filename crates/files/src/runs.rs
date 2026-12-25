use serde_json::{Value as J, json};
use std::sync::{Arc, Mutex, PoisonError};

pub mod place {
    use std::sync::Arc;

    pub fn root_of(place: &str) -> &str {
        match place.strip_prefix("file:").and_then(|rest| rest.find('/')) {
            Some(i) => &place[..5 + i],
            None => place,
        }
    }

    pub fn rel_of(place: &str) -> &str {
        let root = root_of(place);
        place[root.len()..].trim_start_matches('/')
    }

    pub fn name_of(place: &str) -> &str {
        rel_of(place).rsplit('/').next().unwrap_or("")
    }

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

    pub fn join(dir: &str, name: &str) -> Arc<str> {
        if name.is_empty() {
            Arc::from(dir)
        } else {
            Arc::from(format!("{dir}/{name}"))
        }
    }

    pub fn within(inner: &str, outer: &str) -> bool {
        inner == outer
            || (inner.len() > outer.len()
                && inner.starts_with(outer)
                && inner.as_bytes()[outer.len()] == b'/')
    }

    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 255
            && !name.contains(['/', '\0'])
            && name != "."
            && name != ".."
    }

    pub fn valid_rel(rel: &str) -> bool {
        !rel.is_empty() && rel.len() <= 4096 && rel.split('/').all(valid_name)
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOp {
    NewFile { dir: Arc<str>, name: Arc<str> },
    NewFolder { dir: Arc<str>, name: Arc<str> },
    Move { entry: Arc<str>, to: Arc<str> },
    Trash { entry: Arc<str> },
    Restore { ticket: Ticket },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub root: Arc<str>,
    pub original: Arc<str>,
    pub stored: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandLanguage {
    Bash,
    Lingua,
}

impl CommandLanguage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bash => "Bash",
            Self::Lingua => "Lingua",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSettings {
    pub language: CommandLanguage,
    pub managed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesRun {
    CommandLanguage { select: Option<CommandLanguage> },
    List { dir: Arc<str>, ignored: bool },
    Search {
        roots: Vec<Arc<str>>,
        query: Arc<str>,
        ignored: bool,
    },
    Op(FileOp),
    Watch { dirs: Vec<Arc<str>> },
    CommandStart { script: Arc<str>, cwd: Arc<str> },
    CommandStop { run: Arc<str> },
    CommandInput { run: Arc<str>, text: Arc<str> },
    CommandHistory,
    CommandOutput {
        run: Arc<str>,
    },
    CommandNew {
        head: Arc<str>,
    },
    KeepDocument {
        source: Arc<str>,
    },
    DocInfo {
        source: Arc<str>,
    },
    DocLayout {
        source: Arc<str>,
        section: u32,
        width: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocInfo {
    pub title: Arc<str>,
    pub sections: u32,
    pub pdf: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocLayout {
    pub section: u32,
    pub width: u32,
    pub height: u32,
}

pub mod doc {
    pub const TILE_HEIGHT: u32 = 512;
    pub const TILE_OVERLAP: u32 = 2;
    pub const MIN_WIDTH: u32 = 128;
    pub const MAX_WIDTH: u32 = 2048;
    pub const MAX_TILE_BYTES: u64 = 64 << 20;
    const PREFIX: &str = "doc-tile:";

    pub fn tile_source(source: &str, section: u32, width: u32, index: u32) -> String {
        format!("{PREFIX}{section}:{width}:{index}:{source}")
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRunInfo {
    pub id: Arc<str>,
    pub script: Arc<str>,
    pub cwd: Arc<str>,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub exit_code: Option<u32>,
    pub error: Option<Arc<str>>,
}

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
    pub fn spec(&self) -> String {
        let list = |v: &[Arc<str>]| J::Array(v.iter().map(|s| J::String(s.to_string())).collect());
        match self {
            FilesRun::List { dir, ignored } => json!({ "files": "list", "dir": &**dir, "ignored": ignored }),
            FilesRun::Search { roots, query, ignored } => json!({ "files": "search", "roots": list(roots), "query": &**query, "ignored": ignored }),
            FilesRun::Op(op) => op.json(),
            FilesRun::Watch { dirs } => json!({ "files": "watch", "dirs": list(dirs) }),
            FilesRun::CommandLanguage { select } => json!({ "files": "command-language", "select": select.map(CommandLanguage::name) }),
            FilesRun::CommandStart { script, cwd } => json!({ "files": "command-start", "script": &**script, "cwd": &**cwd }),
            FilesRun::CommandStop { run } => json!({ "files": "command-stop", "run": &**run }),
            FilesRun::CommandInput { run, text } => json!({ "files": "command-input", "run": &**run, "text": &**text }),
            FilesRun::CommandHistory => json!({ "files": "command-history" }),
            FilesRun::CommandOutput { run } => json!({ "files": "command-output", "run": &**run }),
            FilesRun::CommandNew { head } => json!({ "files": "command-new", "head": &**head }),
            FilesRun::KeepDocument { source } => json!({ "files": "keep-document", "source": &**source }),
            FilesRun::DocInfo { source } => json!({ "files": "doc-info", "source": &**source }),
            FilesRun::DocLayout { source, section, width } => json!({ "files": "doc-layout", "source": &**source, "section": section, "width": width }),
        }
        .to_string()
    }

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
                "command-language" => FilesRun::CommandLanguage {
                    select: match &v["select"] {
                        J::Null => None,
                        J::String(name) if name == "Bash" => Some(CommandLanguage::Bash),
                        J::String(name) if name == "Lingua" => Some(CommandLanguage::Lingua),
                        _ => return Err("Unknown Command language".to_string()),
                    },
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
                "keep-document" => FilesRun::KeepDocument {
                    source: text(&v, "source")?,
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
    pub fn of_command(&self) -> bool {
        matches!(
            self,
            FilesRun::CommandLanguage { .. }
                | FilesRun::CommandStart { .. }
                | FilesRun::CommandStop { .. }
                | FilesRun::CommandInput { .. }
                | FilesRun::CommandHistory
                | FilesRun::CommandOutput { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    pub directory: bool,
    pub link: bool,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundEntry {
    pub root: u32,
    pub path: Arc<str>,
    pub directory: bool,
    pub link: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub entries: Vec<FoundEntry>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpDone {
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
    Restored {
        place: Arc<str>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Folder(Arc<str>),
    Rescan,
    Unavailable(Arc<str>),
}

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
    pub fn put(&self, items: impl IntoIterator<Item = T>) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let was_empty = held.is_empty();
        held.extend(items);
        was_empty && !held.is_empty()
    }

    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Start,
    Next,
    Follow,
}

type AskWaker = Box<dyn Fn() + Send + Sync>;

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
    pub fn ask(&self, ask: Ask) {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ask);
        if let Some(wake) = &*self.waker.lock().unwrap_or_else(PoisonError::into_inner) {
            wake();
        }
    }

    pub fn take(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn waiting(&self) -> bool {
        !self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub fn on_ask(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(wake));
    }
}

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

pub const OUTPUT_LOADING: &str = "Loading saved terminal output…";
pub const OUTPUT_FOLLOWING: &str = "Following output · click the terminal to type";
pub const OUTPUT_PAUSED: &str = "Saved output · Next output advances through the full run";
pub const OUTPUT_END: &str = "End of saved output · read-only";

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
            FilesRun::CommandLanguage { select: None },
            FilesRun::CommandLanguage { select: Some(CommandLanguage::Lingua) },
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
            FilesRun::KeepDocument {
                source: "https://example.org/book.pdf".into(),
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
