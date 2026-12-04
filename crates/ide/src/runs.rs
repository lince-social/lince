//! The runs the IDE starts (`World::run`, Content's C-122): work on a project's files and with
//! the installed language tools that runs off the interaction threads, answered with data. The
//! contract with the Program's adapter, typed, with one source of truth: the IDE starts a run with
//! [`IdeRun::spec`]; the adapter (`crates/interface/src/adapter/ide.rs`) reads the spec with
//! [`IdeRun::parse`], does the work and answers with the reply type named at each run, which the
//! IDE reads with `Reply::get`.
//!
//! **No run names a path** (`05u` #40). A file or a folder is a place: a grant's source —
//! `file:<token>`, what the user picked — followed, inside a granted folder, by `/` and a path
//! ([`place`]). The adapter resolves it inside the grant and refuses what leaves it.
//!
//! **A run that follows something** (files watched, a language server) stays under way until it is
//! stopped or forgotten. What it has to say arrives in a [`Mailbox`], the run's partial result,
//! one shared value for the run's life: progress is latest-only, and nothing put in the mailbox
//! is lost that way. The IDE empties it whenever the run's state changes.

use serde_json::{Value as J, json};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

/// Places inside grants, as text: `file:<token>` and `file:<token>/<path>`.
pub mod place {
    use std::sync::Arc;

    /// The grant a place lies in: `file:<token>`.
    pub fn root_of(place: &str) -> &str {
        match place.strip_prefix("file:").and_then(|rest| rest.find('/')) {
            Some(i) => &place[..5 + i],
            None => place,
        }
    }

    /// The path of a place inside its grant; empty for what was granted itself.
    pub fn rel_of(place: &str) -> &str {
        let root = root_of(place);
        place[root.len()..].trim_start_matches('/')
    }

    /// The last name of a place; empty for what was granted itself.
    pub fn name_of(place: &str) -> &str {
        rel_of(place).rsplit('/').next().unwrap_or("")
    }

    /// `name` (or a path of names) inside folder `dir`.
    pub fn join(dir: &str, name: &str) -> Arc<str> {
        if name.is_empty() {
            Arc::from(dir)
        } else {
            Arc::from(format!("{dir}/{name}"))
        }
    }

    /// One name of a file or folder: not empty, no separator, not `.` or `..`, at most 255 bytes.
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 255
            && !name.contains(['/', '\0'])
            && name != "."
            && name != ".."
    }

    /// A path of names inside a folder (`src/main.rs`), at most 4,096 bytes.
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

/// The most text a language tool is given (the product's limit: 2 MiB).
pub const MAX_TOOL_BYTES: usize = 2 << 20;
/// The most text a recovery draft holds (the product's limit for a file it edits: 16 MiB).
pub const MAX_DRAFT_BYTES: usize = 16 << 20;
/// The most arguments of a tool's command, and the longest one.
pub const MAX_ARGS: usize = 32;
pub const MAX_ARG_BYTES: usize = 4096;

/// A run of the IDE.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeRun {
    /// The entries of folder `dir`: folders first, then by name; without `ignored`, what
    /// `.gitignore` names, `.git` and `.lince-trash` are left out. It ends with a [`Listing`].
    List { dir: Arc<str>, ignored: bool },
    /// The lines of the files under `roots` (as they are on disk) that hold `query`. It ends with
    /// [`Matches`].
    Search {
        roots: Vec<Arc<str>>,
        query: Arc<str>,
        case: bool,
        word: bool,
        ignored: bool,
    },
    /// Follows changes on disk of `files` for as long as the run is under way. Its partial result
    /// is a [`Mailbox`] of the files that changed (`Arc<str>`, as given).
    Watch { files: Vec<Arc<str>> },
    /// Runs the installed program `command` (executable, then arguments) in the project of `file`
    /// with `text` on its standard input: a formatter or a linter. It ends with a [`ToolOutput`].
    Tool {
        file: Arc<str>,
        command: Vec<Arc<str>>,
        text: Arc<str>,
    },
    /// Starts (or starts again) the language server `command` for `language` in the project of
    /// `file`, and follows it for as long as the run is under way: its partial result is a
    /// [`Mailbox`] of [`ServerEvent`]. Stopping the run disconnects the server.
    Connect {
        file: Arc<str>,
        language: Arc<str>,
        command: Vec<Arc<str>>,
    },
    /// Tells the connected server of `language` what `file` holds now. What the server finds
    /// arrives in the [`IdeRun::Connect`] run's mailbox.
    Sync {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
    },
    /// Asks the connected server what completes `text` of `file` at char `at`. It ends with
    /// [`Completions`].
    Complete {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
        at: u64,
    },
    /// Asks the connected server to format `text` of `file`. It ends with [`Edits`].
    Format {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
    },
    /// Keeps `text`, the unsaved text of `file` (shown as `name`), beside the workspace, in place
    /// of the draft kept for it before: what a crash or a quit would lose.
    DraftSave {
        file: Arc<str>,
        name: Arc<str>,
        text: Arc<str>,
    },
    /// Drops the draft kept for `file` (it was saved, or its edits were discarded).
    DraftDrop { file: Arc<str> },
    /// The drafts kept beside the workspace. It ends with [`Drafts`].
    Drafts,
}

fn strings(v: &[Arc<str>]) -> J {
    J::Array(v.iter().map(|s| J::String(s.to_string())).collect())
}

fn text_of(v: &J, key: &str) -> Result<Arc<str>, String> {
    v.get(key)
        .and_then(J::as_str)
        .map(Arc::from)
        .ok_or_else(|| format!("the run has no `{key}`"))
}

fn place_of(v: &J, key: &str) -> Result<Arc<str>, String> {
    let p = text_of(v, key)?;
    if place::is_place(&p) {
        Ok(p)
    } else {
        Err(format!("`{key}` is not a place inside a grant"))
    }
}

fn flag(v: &J, key: &str) -> bool {
    v.get(key).and_then(J::as_bool).unwrap_or(false)
}

fn list_of(v: &J, key: &str) -> Result<Vec<Arc<str>>, String> {
    v.get(key)
        .and_then(J::as_array)
        .ok_or_else(|| format!("the run has no `{key}`"))?
        .iter()
        .map(|s| {
            s.as_str()
                .map(Arc::from)
                .ok_or_else(|| format!("`{key}` holds something that is not text"))
        })
        .collect()
}

/// A tool's command: at least the executable, within the limits.
fn command_of(v: &J) -> Result<Vec<Arc<str>>, String> {
    let c = list_of(v, "command")?;
    if c.is_empty()
        || c.len() > MAX_ARGS
        || c.iter()
            .any(|a| a.len() > MAX_ARG_BYTES || a.contains('\0'))
        || c[0].is_empty()
    {
        return Err("The command is empty or too long".into());
    }
    Ok(c)
}

fn tool_text(v: &J) -> Result<Arc<str>, String> {
    let t = text_of(v, "text")?;
    if t.len() > MAX_TOOL_BYTES {
        Err("Language tools are limited to files up to 2 MiB".into())
    } else {
        Ok(t)
    }
}

impl IdeRun {
    /// The run as the text `World::run` takes.
    pub fn spec(&self) -> String {
        match self {
            IdeRun::List { dir, ignored } => json!({ "ide": "list", "dir": &**dir, "ignored": ignored }),
            IdeRun::Search { roots, query, case, word, ignored } => json!({ "ide": "search", "roots": strings(roots), "query": &**query, "case": case, "word": word, "ignored": ignored }),
            IdeRun::Watch { files } => json!({ "ide": "watch", "files": strings(files) }),
            IdeRun::Tool { file, command, text } => json!({ "ide": "tool", "file": &**file, "command": strings(command), "text": &**text }),
            IdeRun::Connect { file, language, command } => json!({ "ide": "connect", "file": &**file, "language": &**language, "command": strings(command) }),
            IdeRun::Sync { file, language, text } => json!({ "ide": "sync", "file": &**file, "language": &**language, "text": &**text }),
            IdeRun::Complete { file, language, text, at } => json!({ "ide": "complete", "file": &**file, "language": &**language, "text": &**text, "at": at }),
            IdeRun::Format { file, language, text } => json!({ "ide": "format", "file": &**file, "language": &**language, "text": &**text }),
            IdeRun::DraftSave { file, name, text } => json!({ "ide": "draft-save", "file": &**file, "name": &**name, "text": &**text }),
            IdeRun::DraftDrop { file } => json!({ "ide": "draft-drop", "file": &**file }),
            IdeRun::Drafts => json!({ "ide": "drafts" }),
        }
        .to_string()
    }

    /// The run `spec` asks for when it is one of the IDE's, or why it does not read; `None` for
    /// another component's spec.
    pub fn parse(spec: &str) -> Option<Result<IdeRun, String>> {
        let v: J = serde_json::from_str(spec).ok()?;
        let kind = v.get("ide")?.as_str()?.to_string();
        Some((|| {
            Ok(match kind.as_str() {
                "list" => IdeRun::List {
                    dir: place_of(&v, "dir")?,
                    ignored: flag(&v, "ignored"),
                },
                "search" => {
                    let roots = list_of(&v, "roots")?;
                    if roots.is_empty() || roots.iter().any(|r| !place::is_place(r)) {
                        return Err("The search has no folder inside a grant".to_string());
                    }
                    IdeRun::Search {
                        roots,
                        query: text_of(&v, "query")?,
                        case: flag(&v, "case"),
                        word: flag(&v, "word"),
                        ignored: flag(&v, "ignored"),
                    }
                }
                "watch" => {
                    let files = list_of(&v, "files")?;
                    if files.iter().any(|f| !place::is_place(f)) {
                        return Err("A watched file is not a place inside a grant".to_string());
                    }
                    IdeRun::Watch { files }
                }
                "tool" => IdeRun::Tool {
                    file: place_of(&v, "file")?,
                    command: command_of(&v)?,
                    text: tool_text(&v)?,
                },
                "connect" => IdeRun::Connect {
                    file: place_of(&v, "file")?,
                    language: text_of(&v, "language")?,
                    command: command_of(&v)?,
                },
                "sync" => IdeRun::Sync {
                    file: place_of(&v, "file")?,
                    language: text_of(&v, "language")?,
                    text: tool_text(&v)?,
                },
                "complete" => IdeRun::Complete {
                    file: place_of(&v, "file")?,
                    language: text_of(&v, "language")?,
                    text: tool_text(&v)?,
                    at: v
                        .get("at")
                        .and_then(J::as_u64)
                        .ok_or("the run has no `at`")?,
                },
                "format" => IdeRun::Format {
                    file: place_of(&v, "file")?,
                    language: text_of(&v, "language")?,
                    text: tool_text(&v)?,
                },
                "draft-save" => {
                    let text = text_of(&v, "text")?;
                    if text.len() > MAX_DRAFT_BYTES {
                        return Err("A recovery draft holds at most 16 MiB".to_string());
                    }
                    IdeRun::DraftSave {
                        file: place_of(&v, "file")?,
                        name: text_of(&v, "name")?,
                        text,
                    }
                }
                "draft-drop" => IdeRun::DraftDrop {
                    file: place_of(&v, "file")?,
                },
                "drafts" => IdeRun::Drafts,
                other => return Err(format!("`{other}` is not a run of the IDE")),
            })
        })())
    }
}

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    pub directory: bool,
}

/// A folder's entries ([`IdeRun::List`]); `truncated` when it holds more than were read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

/// One line of a file that holds what a project search looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// The file, as a place inside the searched folder's grant.
    pub file: Arc<str>,
    /// The line and the column of the match, from 0.
    pub line: u32,
    pub column: u32,
    /// The line's text.
    pub text: Arc<str>,
}

/// What a project search found ([`IdeRun::Search`]); `limited` when there was more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    pub rows: Vec<Match>,
    pub limited: bool,
}

/// A file's unsaved text, kept beside the workspace ([`IdeRun::DraftSave`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    /// The file, as the place it was edited through (its grant may be gone by now).
    pub file: Arc<str>,
    pub name: Arc<str>,
    pub text: Arc<str>,
}

/// The drafts kept ([`IdeRun::Drafts`]), by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drafts(pub Vec<Draft>);

/// What a formatter or a linter wrote ([`IdeRun::Tool`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOutput {
    pub success: bool,
    pub stdout: Arc<str>,
    pub stderr: Arc<str>,
}

/// One edit of a text: chars `range` replaced by `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: Arc<str>,
}

/// Something a language server found in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// The line, from 0, and the char it starts at.
    pub line: u32,
    pub at: u64,
    /// 1 an error, 2 a warning, 3 information, 4 a hint (the protocol's numbers).
    pub severity: u8,
    pub message: Arc<str>,
}

/// One way to complete the text ([`IdeRun::Complete`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: Arc<str>,
    pub edits: Vec<TextEdit>,
}

/// The completions a server offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completions(pub Vec<Completion>);

/// The edits that format a text ([`IdeRun::Format`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edits(pub Vec<TextEdit>);

/// What a connected language server says by itself ([`IdeRun::Connect`]). A server that stops or
/// cannot start ends the run with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    /// It answered the handshake; `formatting`: it can format.
    Ready { formatting: bool },
    /// What it finds in `file` now (all of it: an empty list clears).
    Diagnostics {
        file: Arc<str>,
        items: Vec<Diagnostic>,
    },
}

/// What a following run has to say, in order: the run's partial result, one shared value.
#[derive(Debug)]
pub struct Mailbox<T>(Mutex<Vec<T>>);

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox(Mutex::new(Vec::new()))
    }
}

impl<T> Mailbox<T> {
    /// Adds `items`; whether there is anything to tell.
    pub fn put(&self, items: Vec<T>) -> bool {
        if items.is_empty() {
            return false;
        }
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(items);
        true
    }

    /// Everything put since the last take, in order.
    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "file:0123456789abcdef0123456789abcdef";

    #[test]
    fn every_run_reads_back_from_its_spec() {
        let file: Arc<str> = place::join(ROOT, "src/main.rs");
        let runs = [
            IdeRun::List {
                dir: ROOT.into(),
                ignored: true,
            },
            IdeRun::Search {
                roots: vec![ROOT.into()],
                query: "fn \"x\"".into(),
                case: true,
                word: false,
                ignored: false,
            },
            IdeRun::Watch {
                files: vec![file.clone()],
            },
            IdeRun::Tool {
                file: file.clone(),
                command: vec!["rustfmt".into(), "--emit".into(), "stdout".into()],
                text: "fn main(){}\n".into(),
            },
            IdeRun::Connect {
                file: file.clone(),
                language: "rust".into(),
                command: vec!["rust-analyzer".into()],
            },
            IdeRun::Sync {
                file: file.clone(),
                language: "rust".into(),
                text: "é\n".into(),
            },
            IdeRun::Complete {
                file: file.clone(),
                language: "rust".into(),
                text: "ma".into(),
                at: 2,
            },
            IdeRun::Format {
                file: file.clone(),
                language: "rust".into(),
                text: "x".into(),
            },
            IdeRun::DraftSave {
                file: file.clone(),
                name: "main.rs".into(),
                text: "fn main() {}\n".into(),
            },
            IdeRun::DraftDrop { file },
            IdeRun::Drafts,
        ];
        for run in runs {
            assert_eq!(IdeRun::parse(&run.spec()), Some(Ok(run.clone())), "{run:?}");
        }
    }

    #[test]
    fn another_components_spec_is_not_read_and_a_path_is_refused() {
        assert_eq!(IdeRun::parse("{\"files\":\"list\"}"), None);
        assert_eq!(IdeRun::parse("not json"), None);
        assert!(matches!(
            IdeRun::parse(&json!({ "ide": "list", "dir": "/etc" }).to_string()),
            Some(Err(_))
        ));
        assert!(matches!(
            IdeRun::parse(
                &json!({ "ide": "tool", "file": ROOT, "command": [], "text": "" }).to_string()
            ),
            Some(Err(_))
        ));
        assert!(matches!(
            IdeRun::parse(&json!({ "ide": "fly" }).to_string()),
            Some(Err(_))
        ));
        assert!(
            place::is_place(ROOT)
                && place::is_place(&place::join(ROOT, "a/b.rs"))
                && !place::is_place("file:xyz")
                && !place::is_place(&format!("{ROOT}/../x"))
        );
        assert_eq!(
            (
                place::root_of(&format!("{ROOT}/a/b.rs")),
                place::rel_of(&format!("{ROOT}/a/b.rs")),
                place::name_of(&format!("{ROOT}/a/b.rs"))
            ),
            (ROOT, "a/b.rs", "b.rs")
        );
    }

    #[test]
    fn a_mailbox_gives_everything_once_in_order() {
        let m: Mailbox<u8> = Mailbox::default();
        assert!(!m.put(vec![]));
        assert!(m.put(vec![1, 2]) && m.put(vec![3]));
        assert_eq!(m.take(), vec![1, 2, 3]);
        assert!(m.take().is_empty());
    }
}
