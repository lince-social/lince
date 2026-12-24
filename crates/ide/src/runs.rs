use serde_json::{Value as J, json};
use std::ops::Range;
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

    pub fn join(dir: &str, name: &str) -> Arc<str> {
        if name.is_empty() {
            Arc::from(dir)
        } else {
            Arc::from(format!("{dir}/{name}"))
        }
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

pub const MAX_TOOL_BYTES: usize = 2 << 20;
pub const MAX_DRAFT_BYTES: usize = 16 << 20;
pub const MAX_ARGS: usize = 32;
pub const MAX_ARG_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeRun {
    LinguaLookup {
        token: Arc<str>,
        open: bool,
    },
    Lingua {
        text: Arc<str>,
        format: bool,
        file: bool,
    },
    List {
        dir: Arc<str>,
        ignored: bool,
    },
    Search {
        roots: Vec<Arc<str>>,
        query: Arc<str>,
        case: bool,
        word: bool,
        ignored: bool,
    },
    Watch {
        files: Vec<Arc<str>>,
    },
    Tool {
        file: Arc<str>,
        command: Vec<Arc<str>>,
        text: Arc<str>,
    },
    Connect {
        file: Arc<str>,
        language: Arc<str>,
        command: Vec<Arc<str>>,
    },
    Sync {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
    },
    Complete {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
        at: u64,
    },
    Format {
        file: Arc<str>,
        language: Arc<str>,
        text: Arc<str>,
    },
    DraftSave {
        file: Arc<str>,
        name: Arc<str>,
        text: Arc<str>,
    },
    DraftDrop {
        file: Arc<str>,
    },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinguaMatch {
    pub label: Arc<str>,
    pub token: Arc<str>,
}

pub fn lingua_token(token: &str, prefix: bool) -> bool {
    let Some(name) = token.strip_prefix(['@', '#']) else {
        return false;
    };
    if name.is_empty() {
        return prefix;
    }
    let valid = |c: char| c == '_' || (c.is_alphanumeric() && (prefix || c.is_ascii()));
    let mut chars = name.chars();
    name.len() <= 256
        && chars.next().is_some_and(valid)
        && chars.all(|c| valid(c) || matches!(c, '.' | '-' | '/'))
}

impl IdeRun {
    pub fn spec(&self) -> String {
        match self {
            IdeRun::LinguaLookup { token, open } => json!({ "ide": "lingua-lookup", "token": &**token, "open": open }),
            IdeRun::Lingua { text, format, file } => json!({ "ide": "lingua", "text": &**text, "format": format, "file": file }),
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

    pub fn parse(spec: &str) -> Option<Result<IdeRun, String>> {
        let v: J = serde_json::from_str(spec).ok()?;
        let kind = v.get("ide")?.as_str()?.to_string();
        Some((|| {
            Ok(match kind.as_str() {
                "lingua-lookup" => {
                    let token = text_of(&v, "token")?;
                    let open = flag(&v, "open");
                    if !lingua_token(&token, !open) || (open && !token.starts_with('@')) {
                        return Err("Invalid Lingua reference".into());
                    }
                    IdeRun::LinguaLookup { token, open }
                }
                "lingua" => IdeRun::Lingua {
                    text: tool_text(&v)?,
                    format: flag(&v, "format"),
                    file: flag(&v, "file"),
                },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    pub directory: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub file: Arc<str>,
    pub line: u32,
    pub column: u32,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    pub rows: Vec<Match>,
    pub limited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub file: Arc<str>,
    pub name: Arc<str>,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drafts(pub Vec<Draft>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOutput {
    pub success: bool,
    pub stdout: Arc<str>,
    pub stderr: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinguaReport {
    pub issue: Option<(u32, Arc<str>)>,
    pub formatted: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: u32,
    pub at: u64,
    pub severity: u8,
    pub message: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: Arc<str>,
    pub edits: Vec<TextEdit>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completions(pub Vec<Completion>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edits(pub Vec<TextEdit>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Ready {
        formatting: bool,
    },
    Diagnostics {
        file: Arc<str>,
        items: Vec<Diagnostic>,
    },
}

#[derive(Debug)]
pub struct Mailbox<T>(Mutex<Vec<T>>);

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox(Mutex::new(Vec::new()))
    }
}

impl<T> Mailbox<T> {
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
            IdeRun::LinguaLookup {
                token: "@fruit/apple.v2".into(),
                open: true,
            },
            IdeRun::LinguaLookup {
                token: "#tó".into(),
                open: false,
            },
            IdeRun::Lingua {
                text: "print(42);".into(),
                format: false,
                file: true,
            },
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
