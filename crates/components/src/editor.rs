//! The code editor (`05ae` B, `05b` §7) on Content's code view.
//!
//! The text is a rope ([`Doc`]): an edit costs about a microsecond wherever it is. A keystroke
//! edits the rope, tells the view which lines changed (one, inside a line) and moves the caret;
//! the line is laid out again and drawn in its previous colours. Syntax colours are worked out on
//! a worker from a snapshot of the rope ([`World::job`]): incrementally, from the edited line
//! until the lexer's state at the start of a line is what it was, and only for the lines in view;
//! the new colours arrive a frame later and paint the lines they change. Several editors of one
//! document share its text and history, each with its own caret and scroll.

use lince_content::code::{CodeDef, CodeMarks, LineFn};
use lince_content::reactive::{Host, RtExt};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics, NIL};
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::keys::keysym;
use lince_content::text::{mono_byte, mono_col, Spans};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, ShellEvent, World};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Which syntax colours a text gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Syntax {
    #[default]
    Plain,
    /// Rust and languages close to it: keywords, strings, comments, numbers.
    Rust,
}

impl Syntax {
    /// The colouring for a file of this name.
    pub fn for_name(name: &str) -> Syntax {
        if name.ends_with(".rs") { Syntax::Rust } else { Syntax::Plain }
    }
}

/// The four token classes (`02c` §7.2), each a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Str,
    Comment,
    Number,
}

impl Token {
    pub fn colour(self) -> u32 {
        match self {
            Token::Keyword => rgba(136, 57, 239, 255),
            Token::Str => rgba(64, 140, 40, 255),
            Token::Comment => rgba(130, 134, 150, 255),
            Token::Number => rgba(214, 100, 20, 255),
        }
    }
}

/// The lexer's state at the start of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineState {
    #[default]
    Code,
    /// Inside block comments, this deep.
    Comment(u8),
    /// Inside a string.
    Str,
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];

/// Lexes one line from `state`: its tokens (byte ranges of the line) into `out`, and the state
/// the next line starts in.
pub fn lex_line(syntax: Syntax, line: &str, mut state: LineState, out: &mut Vec<(Range<usize>, Token)>) -> LineState {
    out.clear();
    if syntax == Syntax::Plain {
        return LineState::Code;
    }
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match state {
            LineState::Comment(depth) => {
                let start = i;
                let mut d = depth;
                while i < b.len() && d > 0 {
                    if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        d -= 1;
                        i += 2;
                    } else if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        d = d.saturating_add(1);
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                out.push((start..i, Token::Comment));
                state = if d == 0 { LineState::Code } else { LineState::Comment(d) };
            }
            LineState::Str => {
                let start = i;
                let mut closed = false;
                while i < b.len() {
                    if b[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    if b[i - 1] == b'"' {
                        closed = true;
                        break;
                    }
                }
                let i2 = i.min(b.len());
                out.push((start..i2, Token::Str));
                i = i2;
                state = if closed { LineState::Code } else { LineState::Str };
            }
            LineState::Code => {
                let c = b[i];
                if c == b'/' && b.get(i + 1) == Some(&b'/') {
                    out.push((i..b.len(), Token::Comment));
                    i = b.len();
                } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
                    state = LineState::Comment(1);
                    // The opening is part of the comment.
                    let start = i;
                    i += 2;
                    let before = out.len();
                    state = lex_comment_rest(b, &mut i, state);
                    out.truncate(before);
                    out.push((start..i, Token::Comment));
                } else if c == b'"' {
                    let start = i;
                    i += 1;
                    let mut closed = false;
                    while i < b.len() {
                        if b[i] == b'\\' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        if b[i - 1] == b'"' {
                            closed = true;
                            break;
                        }
                    }
                    let i2 = i.min(b.len());
                    out.push((start..i2, Token::Str));
                    i = i2;
                    if !closed {
                        state = LineState::Str;
                    }
                } else if c == b'\'' {
                    // A character ('a', '\n') or a lifetime ('a): a character closes soon.
                    let close = b[i + 1..].iter().take(4).position(|&x| x == b'\'').map(|p| i + 1 + p);
                    match close {
                        Some(e) if e > i + 1 && (e == i + 2 || b[i + 1] == b'\\' || !line.is_char_boundary(i + 2)) => {
                            out.push((i..e + 1, Token::Str));
                            i = e + 1;
                        }
                        _ => i += 1,
                    }
                } else if c.is_ascii_digit() {
                    let start = i;
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                        if b[i] == b'.' && !b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                            break;
                        }
                        i += 1;
                    }
                    out.push((start..i, Token::Number));
                } else if c.is_ascii_alphabetic() || c == b'_' {
                    let start = i;
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                        i += 1;
                    }
                    if KEYWORDS.contains(&&line[start..i]) {
                        out.push((start..i, Token::Keyword));
                    }
                } else {
                    // One character (UTF-8 continuation bytes are skipped with it).
                    i += 1;
                    while i < b.len() && (b[i] & 0xC0) == 0x80 {
                        i += 1;
                    }
                }
            }
        }
    }
    state
}

fn lex_comment_rest(b: &[u8], i: &mut usize, state: LineState) -> LineState {
    let LineState::Comment(mut d) = state else {
        return state;
    };
    while *i < b.len() && d > 0 {
        if b[*i] == b'*' && b.get(*i + 1) == Some(&b'/') {
            d -= 1;
            *i += 2;
        } else if b[*i] == b'/' && b.get(*i + 1) == Some(&b'*') {
            d = d.saturating_add(1);
            *i += 2;
        } else {
            *i += 1;
        }
    }
    if d == 0 { LineState::Code } else { LineState::Comment(d) }
}

/// Line `i` of a rope without its line break.
pub fn line_text(rope: &Rope, i: usize) -> Cow<'_, str> {
    if i >= rope.len_lines() {
        return Cow::Borrowed("");
    }
    let l: Cow<str> = rope.line(i).into();
    match l {
        Cow::Borrowed(s) => Cow::Borrowed(s.trim_end_matches(['\n', '\r'])),
        Cow::Owned(mut s) => {
            while s.ends_with('\n') || s.ends_with('\r') {
                s.pop();
            }
            Cow::Owned(s)
        }
    }
}

/// The lexer's states per line, kept on the worker side between jobs: `states[i]` is the state
/// line `i` starts in, known for a prefix of the lines.
#[derive(Debug, Default)]
pub struct LexCache {
    syntax: Syntax,
    states: Vec<LineState>,
    /// Lines lexed, for the counters.
    pub lexed: u64,
}

impl LexCache {
    pub fn new(syntax: Syntax) -> LexCache {
        LexCache { syntax, states: vec![LineState::Code], lexed: 0 }
    }

    /// Lines `first..first + removed` became `inserted` lines: the states after them move, and
    /// are worked out again from `first` until a line starts in the state it started in before.
    pub fn edit(&mut self, rope: &Rope, first: usize, removed: usize, inserted: usize) {
        let n = self.states.len();
        if first >= n {
            return;
        }
        let lo = (first + 1).min(n);
        let hi = (first + removed.max(1)).min(n);
        self.states.splice(lo..hi, std::iter::repeat_n(LineState::Code, inserted.saturating_sub(1)));
        let changed_end = first + inserted.max(1);
        let mut tmp = Vec::new();
        let mut k = first;
        while k + 1 < self.states.len() {
            let s = lex_line(self.syntax, &line_text(rope, k), self.states[k], &mut tmp);
            self.lexed += 1;
            if k + 1 >= changed_end && self.states[k + 1] == s {
                break;
            }
            self.states[k + 1] = s;
            k += 1;
        }
    }

    /// Knows the state of every line up to `upto`.
    fn extend(&mut self, rope: &Rope, upto: usize) {
        let upto = upto.min(rope.len_lines());
        let mut tmp = Vec::new();
        while self.states.len() <= upto {
            let k = self.states.len() - 1;
            let s = lex_line(self.syntax, &line_text(rope, k), self.states[k], &mut tmp);
            self.lexed += 1;
            self.states.push(s);
        }
    }

    /// The colour spans of lines `lines`.
    pub fn spans(&mut self, rope: &Rope, lines: Range<usize>) -> Vec<(u32, Option<Spans>)> {
        let lines = lines.start.min(rope.len_lines())..lines.end.min(rope.len_lines());
        self.extend(rope, lines.end);
        let mut out = Vec::with_capacity(lines.len());
        let mut tokens = Vec::new();
        for i in lines {
            lex_line(self.syntax, &line_text(rope, i), self.states[i], &mut tokens);
            self.lexed += 1;
            let spans: Option<Spans> = (!tokens.is_empty()).then(|| tokens.iter().map(|(r, t)| (r.clone(), t.colour())).collect::<Vec<_>>().into());
            out.push((i as u32, spans));
        }
        out
    }
}

/// One undoable step: at char `at`, `removed` was taken out and `inserted` put in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    caret_before: usize,
    caret_after: usize,
}

/// A caret: a char index, the other end of a selection, the column Up and Down aim for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub anchor: Option<usize>,
    pub goal: Option<u32>,
}

impl Caret {
    fn selection(&self) -> Option<Range<usize>> {
        let a = self.anchor?;
        (a != self.at).then(|| a.min(self.at)..a.max(self.at))
    }
}

/// A view of a document: an editor's code view and caret.
struct View {
    item: ItemId,
    node: NodeIdx,
    caret: Caret,
}

/// A text being edited, shared by every editor that shows it: the rope, the history, the syntax
/// colours worked out so far.
pub struct Doc {
    pub rope: Rope,
    pub tab: u8,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Bumped on every edit.
    pub revision: u64,
    syntax: Syntax,
    colours: FxHashMap<u32, Option<Spans>>,
    lexer: Arc<Mutex<LexCache>>,
    /// Edits not yet given to the lexer, and the lines wanted in colour.
    edits: Vec<(usize, usize, usize)>,
    wanted: Option<Range<usize>>,
    lexing: bool,
    views: Vec<View>,
    /// The file it was opened from (an opaque handle from a grant), the stamp of the bytes on
    /// disk as last read or written, and where the newest save stands (C-92).
    pub file: Option<Arc<str>>,
    disk: Option<u64>,
    saving: Option<(lince_content::bus::MutationId, u64)>,
    status: Option<lince_content::reactive::Signal<Option<Arc<str>>>>,
    /// The lines (from 0) the last check of an effect's program found something on, with what
    /// (stage DS-83): drawn in the error colour while the text is the one checked.
    findings: Vec<(u32, Arc<str>)>,
    /// Its key in the editors' store: a document of its own (no file) is saved by its owner
    /// through [`SAVE_DOCUMENT`].
    key: Option<Arc<str>>,
}

/// The colour of a line the check of an effect's program found something on (stage DS-83).
pub const FINDING: u32 = rgba(196, 40, 40, 255);

/// The document key of the source of effect `effect` (its record): an editor showing it hears the
/// check of each text it shows (`ShellEvent::EffectChecked`, stage DS-83).
pub fn effect_doc(effect: u64) -> Arc<str> {
    Arc::from(format!("effect:{effect}"))
}

/// The named event an editor sends from the root on Ctrl+S for a document of its own (no file
/// grant), carrying a [`SaveDocument`]: the tool that owns the document saves it, showing
/// [`set_status`] and then the receipt (the Program saves an effect's source, F5). A document
/// nobody owns is not saved and says nothing.
pub const SAVE_DOCUMENT: &str = "save-document";

/// What [`SAVE_DOCUMENT`] carries: the document's key and its text.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveDocument {
    pub key: Arc<str>,
    pub text: Arc<str>,
}

/// The status line of the editors of document `key` ("Saving…"; `None` clears it).
pub fn set_status(w: &mut World, docs: &DocStore, key: &str, text: Option<Arc<str>>) {
    let status = docs.doc(key).and_then(|d| d.borrow().status);
    if let Some(s) = status {
        w.set(s, text);
    }
}

/// The receipt of a [`SAVE_DOCUMENT`] on the status line: "Saved", or "Not saved:" and why, the
/// text kept as it is for the user to fix.
pub fn saved(w: &mut World, docs: &DocStore, key: &str, result: Result<(), Arc<str>>) {
    let message = match result {
        Ok(()) => Arc::from("Saved"),
        Err(why) => Arc::from(format!("Not saved: {why}")),
    };
    set_status(w, docs, key, Some(message));
}

/// The effect a document key names, if it is an effect's source.
fn effect_of(doc: &str) -> Option<u64> {
    doc.strip_prefix("effect:").and_then(|s| s.parse().ok())
}

/// The most undo steps a document keeps.
pub const MAX_UNDO: usize = 10_000;

impl Doc {
    /// How it is coloured.
    pub fn syntax(&self) -> Syntax {
        self.syntax
    }

    /// Whether editor item `item` shows it.
    pub fn shown_in(&self, item: ItemId) -> bool {
        self.views.iter().any(|v| v.item == item && v.node != NIL)
    }

    pub fn new(text: &str, syntax: Syntax, tab: u8) -> Rc<RefCell<Doc>> {
        Rc::new(RefCell::new(Doc {
            rope: Rope::from_str(text),
            tab: tab.max(1),
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            syntax,
            colours: FxHashMap::default(),
            lexer: Arc::new(Mutex::new(LexCache::new(syntax))),
            edits: Vec::new(),
            wanted: None,
            lexing: false,
            views: Vec::new(),
            file: None,
            disk: None,
            saving: None,
            status: None,
            findings: Vec::new(),
            key: None,
        }))
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    fn view(&self, item: ItemId) -> Option<&View> {
        self.views.iter().find(|v| v.item == item)
    }

    /// The caret of the editor item `item` shows this document in.
    pub fn caret(&self, item: ItemId) -> Option<Caret> {
        self.view(item).map(|v| v.caret)
    }

    fn view_mut(&mut self, item: ItemId) -> Option<&mut View> {
        self.views.iter_mut().find(|v| v.item == item)
    }

    /// (line, column) of char `at`.
    fn line_col(&self, at: usize) -> (u32, u32) {
        let at = at.min(self.rope.len_chars());
        let line = self.rope.char_to_line(at);
        let start = self.rope.line_to_char(line);
        let ls = self.rope.line(line);
        let b = ls.char_to_byte(at - start);
        (line as u32, mono_col(&line_text(&self.rope, line), b, self.tab))
    }

    /// The char at column `col` of line `line` (the nearest boundary).
    fn char_at(&self, line: u32, col: u32) -> usize {
        let line = (line as usize).min(self.rope.len_lines().saturating_sub(1));
        let text = line_text(&self.rope, line);
        let b = mono_byte(&text, col, self.tab);
        self.rope.line_to_char(line) + text[..b].chars().count()
    }

    /// The end of line `line`, before its break.
    fn line_end(&self, line: usize) -> usize {
        self.rope.line_to_char(line) + line_text(&self.rope, line).chars().count()
    }
}

/// What an editor item shows (plain data: the Program may make it on another thread).
#[derive(Clone, Debug, PartialEq)]
pub struct EditorDef {
    /// The document: editors with the same key share one text and one history (a file's path).
    pub doc: Arc<str>,
    /// Its text, when this is the first editor of it.
    pub text: Arc<str>,
    pub syntax: Syntax,
    pub tab: u8,
    /// A monospace face.
    pub face: u16,
    pub size: f32,
}

/// The documents open in editors, by key (one per Content thread, in `Tools`).
#[derive(Default)]
pub struct DocStore {
    docs: RefCell<FxHashMap<Arc<str>, Rc<RefCell<Doc>>>>,
    /// The editors showing a file the user picked, and what to save for each (C-108).
    picked: RefCell<FxHashMap<ItemId, EditorDef>>,
}

/// Whether a document key names a file read through a grant (`file:<token>[/<path>]`) or in
/// Lince's own files (`files/<path>`), rather than a document of its own (C-92).
pub fn is_file_source(doc: &str) -> bool {
    doc.starts_with("file:") || doc.starts_with("files/")
}

impl std::fmt::Debug for DocStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocStore").field("docs", &self.docs.borrow().len()).finish()
    }
}

impl DocStore {
    /// The document of `def`, opened from its text the first time.
    pub fn open(&self, def: &EditorDef) -> Rc<RefCell<Doc>> {
        self.docs
            .borrow_mut()
            .entry(def.doc.clone())
            .or_insert_with(|| {
                let doc = Doc::new(&def.text, def.syntax, def.tab);
                doc.borrow_mut().key = Some(def.doc.clone());
                doc
            })
            .clone()
    }

    /// An open document.
    pub fn doc(&self, key: &str) -> Option<Rc<RefCell<Doc>>> {
        self.docs.borrow().get(key).cloned()
    }

    /// What editor `item` saves when it shows a file the user picked (`Tools::settings`): its
    /// definition keyed by the file's source, with no text (the file is read again).
    pub fn picked(&self, item: ItemId) -> Option<EditorDef> {
        self.picked.borrow().get(&item).cloned()
    }

    /// Editor `item` went.
    pub fn forget(&self, item: ItemId) {
        self.picked.borrow_mut().remove(&item);
    }

    /// The document of `def`, read from `file` (an opaque handle from a grant: Lince's `files/`
    /// folder, a file the user picked or dropped) the first time: it shows empty until the bytes
    /// land, then holds them as text; Ctrl+S writes it back, guarded by the stamp of what was
    /// read (C-92).
    pub fn open_file(&self, w: &mut World, def: &EditorDef, file: Arc<str>) -> Rc<RefCell<Doc>> {
        if let Some(d) = self.docs.borrow().get(&def.doc) {
            return d.clone();
        }
        let doc = Doc::new("", def.syntax, def.tab);
        {
            let root = w.rt().root();
            let status = w.within(root, |w| w.signal(None));
            let mut d = doc.borrow_mut();
            d.file = Some(file.clone());
            d.status = Some(status);
            w.set(status, Some(Arc::from("Opening…")));
        }
        self.docs.borrow_mut().insert(def.doc.clone(), doc.clone());
        let id = w.fetch(&file, MAX_FILE);
        let d2 = doc.clone();
        let root = w.rt().root();
        // Once: the answer is kept, and other fetches landing run this again.
        let done = Rc::new(std::cell::Cell::new(false));
        w.within(root, |w| {
            w.effect(move |w| {
                if done.get() {
                    return;
                }
                let Some(got) = w.fetched(id) else {
                    return;
                };
                done.set(true);
                let status = d2.borrow().status;
                let message = match got {
                    Ok(bytes) => match std::str::from_utf8(&bytes) {
                        Ok(text) => {
                            let text = text.to_string();
                            w.untrack(|w| load(w, &d2, &text));
                            // The stamp the next save is guarded by: on a worker for a large file.
                            if bytes.len() > 1 << 20 {
                                let d3 = d2.clone();
                                let b = bytes.clone();
                                w.job(move || lince_content::bus::file_stamp(&b), move |_w: &mut World, h: u64| d3.borrow_mut().disk = Some(h));
                            } else {
                                d2.borrow_mut().disk = Some(lince_content::bus::file_stamp(&bytes));
                            }
                            None
                        }
                        Err(_) => Some(Arc::from("This file is not UTF-8 text")),
                    },
                    Err(why) => Some(why),
                };
                if let Some(s) = status {
                    w.set(s, message);
                }
            });
        });
        doc
    }

    /// Closes a document no editor shows any more.
    pub fn close(&self, key: &str) {
        self.docs.borrow_mut().remove(key);
    }
}

/// The most bytes of a file the editor opens or writes (the Backend's limit).
pub const MAX_FILE: u64 = 64 << 20;

/// A document's whole text replaced by `text` (its file's bytes landed): every editor of it shows
/// it from the top; not an undo step.
fn load(w: &mut World, doc: &Rc<RefCell<Doc>>, text: &str) {
    let item = doc.borrow().views.first().map(|v| v.item);
    match item {
        Some(item) => {
            let len = doc.borrow().rope.len_chars();
            edit(w, doc, item, 0..len, text, false);
            set_caret(w, doc, item, 0, false, None);
        }
        None => {
            let mut d = doc.borrow_mut();
            d.rope = Rope::from_str(text);
            d.revision += 1;
        }
    }
}

/// Writes the document back to its file (Ctrl+S), guarded by the stamp of what is on disk: a
/// file that changed meanwhile is refused and says so, for the user to review (C-92).
fn save(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    let (file, bytes, expect, status) = {
        let d = doc.borrow();
        let Some(file) = d.file.clone() else {
            // A document of its own: its owner saves it (`SAVE_DOCUMENT`, delivered after this
            // turn).
            let Some(key) = d.key.clone() else {
                return;
            };
            let text = Arc::from(d.rope.to_string());
            drop(d);
            let (root, name) = (w.rt.root(), w.rt.event_name(SAVE_DOCUMENT));
            w.emit(root, name, Rc::new(SaveDocument { key, text }));
            return;
        };
        let text = d.rope.to_string();
        (file, Arc::<[u8]>::from(text.into_bytes()), d.disk, d.status)
    };
    if bytes.len() as u64 > MAX_FILE {
        if let Some(s) = status {
            w.set(s, Some(Arc::from("The file is larger than 64 MiB")));
        }
        return;
    }
    let id = w.save_file(&file, bytes, expect);
    doc.borrow_mut().saving = Some((id, 0));
    if let Some(s) = status {
        w.set(s, Some(Arc::from("Saving…")));
    }
    let d2 = doc.clone();
    w.on_saved(id, move |w: &mut World, outcome: lince_content::bus::SaveOutcome| {
        use lince_content::bus::SaveOutcome;
        let mut d = d2.borrow_mut();
        if d.saving.is_some_and(|(i, _)| i == id) {
            d.saving = None;
        }
        let message: Arc<str> = match outcome {
            SaveOutcome::Accepted { hash } => {
                d.disk = Some(hash);
                Arc::from("Saved")
            }
            // The file changed on disk: the editor keeps the text for the user to review.
            SaveOutcome::Changed(why) => Arc::from(format!("Not saved: {why}")),
            SaveOutcome::Refused(why) | SaveOutcome::Failed(why) => Arc::from(format!("Not saved: {why}")),
        };
        let status = d.status;
        drop(d);
        if let Some(s) = status {
            w.set(s, Some(message));
        }
    });
}

/// The builder of an editor over `doc`, in `face` (monospace) at `size`.
pub fn editor(doc: Rc<RefCell<Doc>>, face: u16, size: f32) -> Builder {
    editor_with(doc, face, size, None)
}

/// The code editor of `def` through `Tools`: as [`editor`], and Ctrl+O opens a file the user
/// picks in the interface's picker (`05u` #40, C-99): the item then shows that file's document,
/// read through its grant and saved back with Ctrl+S.
pub fn editor_in(def: EditorDef, docs: Rc<DocStore>) -> Builder {
    // An editor saved while it showed a picked file (C-108): its document is read through the
    // grant again when the item is built.
    if def.text.is_empty() && is_file_source(&def.doc) && docs.doc(&def.doc).is_none() {
        return Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
            let doc = docs.open_file(w, &def, def.doc.clone());
            docs.picked.borrow_mut().insert(item, def.clone());
            let b = editor_with(doc, def.face, def.size, Some((def.clone(), docs.clone())));
            b(w, item, root);
        });
    }
    let doc = docs.open(&def);
    let (face, size) = (def.face, def.size);
    editor_with(doc, face, size, Some((def, docs)))
}

/// The editor item shows the file the user picked: its document opened through the grant.
fn open_picked(w: &mut World, item: ItemId, def: &EditorDef, docs: &Rc<DocStore>, grant: &lince_content::vocab::FileGrant) {
    let source: Arc<str> = Arc::from(&*grant.source);
    let def = EditorDef { doc: source.clone(), text: Arc::from(""), syntax: Syntax::for_name(&grant.name), ..def.clone() };
    docs.open_file(w, &def, source);
    // Saved as the item's settings: the file opens there again after a restart (C-108).
    docs.picked.borrow_mut().insert(item, def.clone());
    w.set_builder(item, editor_in(def, docs.clone()));
}

fn editor_with(doc: Rc<RefCell<Doc>>, face: u16, size: f32, files: Option<(EditorDef, Rc<DocStore>)>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let files = files.clone();
        let doc = doc.clone();
        let style = TextStyle { face, size, line_height: 1.4, colour: rgba(36, 38, 46, 255) };
        let d2 = doc.clone();
        let line: LineFn = Rc::new(move |w: &mut World, i: u32| {
            let (text, spans, want) = {
                let d = d2.borrow();
                let text: Arc<str> = Arc::from(&*line_text(&d.rope, i as usize));
                match d.colours.get(&i) {
                    Some(s) => (text, s.clone(), false),
                    None => (text, None, d.syntax != Syntax::Plain),
                }
            };
            if want {
                want_colours(w, &d2, i as usize);
            }
            // A line the effect's check found something on, in the error colour (stage DS-83).
            if d2.borrow().findings.iter().any(|f| f.0 == i) {
                let all: Spans = Arc::from(vec![(0..text.len(), FINDING)]);
                return (text, Some(all));
            }
            (text, spans)
        });
        let d3 = doc.clone();
        let (count, tab) = {
            let d = doc.borrow();
            (d.rope.len_lines() as u32, d.tab)
        };
        let def = CodeDef {
            count,
            style,
            tab,
            on_press: Some(Rc::new(move |w: &mut World, view, line, col, clicks, mods| {
                w.set_focus(Some(view));
                press(w, &d3, item, line, col, clicks, mods.has(lince_content::vocab::Mods::SHIFT));
            })),
        };
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE);
        let bar = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)), Visual::NONE);
        let view = w.code_view(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(4.0), Visual { fill: rgba(250, 250, 248, 255), ..Visual::NONE }, def, line);
        let find = Finder::new(w);
        find_bar(w, &doc, item, view, bar, find);
        // An effect's source says what its check found on that line (stage DS-83).
        let effect = files.as_ref().and_then(|(def, _)| effect_of(&def.doc));
        if effect.is_some() && doc.borrow().status.is_none() {
            // In the runtime's root scope, as a file's: the document outlives its editors.
            let scope = w.rt().root();
            let s = w.within(scope, |w| w.signal(None));
            doc.borrow_mut().status = Some(s);
        }
        // Where the file stands (opening, saving, saved, or why not): a line under the text while
        // there is something to say, so the text never moves for it.
        let status = doc.borrow().status;
        if let Some(status) = status {
            let foot = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)), Visual::NONE);
            w.effect(move |w| {
                let Some(m) = w.get(status).filter(|m| !m.is_empty()) else {
                    return;
                };
                let t = w.label(foot, LayoutStyle::default().pad(4.0), TextStyle { face: 0, size: 12.0, line_height: 1.3, colour: rgba(96, 102, 116, 255) }, &m);
                w.semantics(t, Semantics { role: Role::Label, name: Some("file status".into()), live: Some(lince_content::rows::Live::Polite), ..Default::default() });
            });
        }
        {
            let mut d = doc.borrow_mut();
            let caret = d.view(item).map(|v| v.caret).unwrap_or_default();
            d.views.retain(|v| v.item != item);
            d.views.push(View { item, node: view, caret });
        }
        show_marks(w, &doc, item);
        // The check of the effect whose source this is: its findings marked while the text is
        // the one checked; a report for an older text is dropped (stage DS-83).
        if let Some(effect) = effect {
            let dc = doc.clone();
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                if let ShellEvent::EffectChecked { effect: e, revision, diagnostics } = ev
                    && *e == effect
                    && lince_content::vocab::source_revision(&dc.borrow().text()) == *revision
                {
                    mark_findings(w, &dc, diagnostics);
                }
            }));
        }
        let h = w.rows.handlers.entry(view).or_default();
        h.focusable = true;
        let dk = doc.clone();
        let opens = files.is_some();
        // The file the user picks for this item (Ctrl+O): shown here; a refusal said under the
        // text, or as a notice when the document has no file line.
        if let Some((def, docs)) = files {
            let ds = doc.clone();
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                ShellEvent::FileGranted { item: i, grants } if *i == item => {
                    if let Some(g) = grants.first() {
                        open_picked(w, item, &def, &docs, g);
                    }
                }
                ShellEvent::FileRefused { item: i, reason } if *i == item && &**reason != lince_content::files::CANCELLED => {
                    let status = ds.borrow().status;
                    match status {
                        Some(s) => w.set(s, Some(Arc::from(&**reason))),
                        None => w.notices.push(Arc::from(&**reason)),
                    }
                }
                _ => {}
            }));
        }
        let h = w.rows.handlers.entry(view).or_default();
        h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
            use lince_content::vocab::Mods;
            // Ctrl+O asks the user for a file to open here (the interface's picker).
            if opens && mods.has(Mods::CTRL) && (ks == 0x6f || ks == 0x4f) {
                // Kept across restarts where the Program keeps grants (a pinned editor): the
                // editor saves the file it shows (C-108).
                w.pick_file(item, lince_content::vocab::FileMode::ReadWrite, lince_content::vocab::FileScope::File, true);
                return true;
            }
            // Ctrl+F finds; F3 and Shift+F3 go to the next and previous match.
            if mods.has(Mods::CTRL) && (ks == keysym::LOWER_F || ks == 0x46) {
                find.open(w, &dk, item);
                return true;
            }
            if ks == keysym::F3 {
                find.step(w, &dk, item, !mods.has(Mods::SHIFT));
                return true;
            }
            // Ctrl+S writes a document opened from a file back to it, and asks a document's
            // owner to save it (`SAVE_DOCUMENT`).
            if mods.has(Mods::CTRL) && (ks == keysym::LOWER_S || ks == 0x53) && (dk.borrow().file.is_some() || dk.borrow().key.is_some()) {
                save(w, &dk);
                return true;
            }
            key(w, &dk, item, ks, mods)
        }));
        let dt = doc.clone();
        h.text = Some(Rc::new(move |w: &mut World, _n, text: &str| {
            insert(w, &dt, item, text);
            true
        }));
        let dc = doc.clone();
        w.on_cleanup(move |_w| {
            if let Some(v) = dc.borrow_mut().view_mut(item) {
                v.node = NIL;
            }
        });
    })
}

/// The most matches a search reports.
pub const MAX_MATCHES: usize = 10_000;

/// Where `needle` occurs in `rope`, as char positions (at most [`MAX_MATCHES`]): run on a worker
/// over a snapshot of the text (`02c` §7.2: "Find ... run on workers over snapshots").
pub fn search(rope: &Rope, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let text = rope.to_string();
    text.match_indices(needle).take(MAX_MATCHES).map(|(b, _)| rope.byte_to_char(b)).collect()
}

/// An editor's find bar: whether it shows, what it found, the search in flight.
#[derive(Clone, Copy)]
struct Finder {
    open: lince_content::reactive::Signal<bool>,
    /// The needle and its matches (char positions); the field that holds the needle.
    found: lince_content::reactive::Signal<(Arc<str>, Arc<[usize]>)>,
    field: lince_content::reactive::Signal<NodeIdx>,
}

impl Finder {
    fn new(w: &mut World) -> Finder {
        Finder { open: w.signal(false), found: w.signal((Arc::from(""), Arc::from([]))), field: w.signal(NIL) }
    }

    /// Opens the bar with the selection as the needle (when it is on one line), focused.
    fn open(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId) {
        let picked: Option<String> = {
            let d = doc.borrow();
            d.view(item).and_then(|v| v.caret.selection()).map(|r| d.rope.slice(r).to_string()).filter(|t| !t.contains('\n') && !t.is_empty())
        };
        w.set(self.open, true);
        let field = w.peek(self.field).unwrap_or(NIL);
        if field != NIL {
            if let Some(t) = picked {
                w.set_field_text(field, &t);
            }
            w.set_focus(Some(field));
        } else if let Some(t) = picked {
            // The bar is made in the next turn: the needle waits for it.
            w.set(self.found, (Arc::from(t), Arc::from([])));
        }
    }

    /// The next match after the caret (or the previous one before it), selected and shown.
    fn step(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, forward: bool) {
        let (needle, matches) = w.peek(self.found).unwrap_or_else(|| (Arc::from(""), Arc::from([])));
        if matches.is_empty() {
            return;
        }
        let Some(c) = doc.borrow().view(item).map(|v| v.caret) else {
            return;
        };
        let (start, end) = c.selection().map_or((c.at, c.at), |r| (r.start, r.end));
        let k = if forward {
            let i = matches.partition_point(|&m| m < end.max(start + usize::from(c.selection().is_some())));
            if i < matches.len() { i } else { 0 }
        } else {
            let i = matches.partition_point(|&m| m < start);
            if i > 0 { i - 1 } else { matches.len() - 1 }
        };
        let at = matches[k];
        let len = needle.chars().count();
        set_caret(w, doc, item, at, false, None);
        set_caret(w, doc, item, at + len, true, None);
    }
}

/// The find bar of an editor, made while it is open: the needle (searched on a worker as it is
/// typed, the newest search wins), how many matches and which; Enter goes to the next match,
/// Shift+Enter to the previous, Escape closes the bar and gives the keyboard back to the text.
fn find_bar(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, view: NodeIdx, bar: NodeIdx, find: Finder) {
    let doc = doc.clone();
    let ink = TextStyle { face: 0, size: 13.0, line_height: 1.3, colour: rgba(36, 38, 46, 255) };
    w.effect(move |w| {
        if !w.get(find.open) {
            w.set(find.field, NIL);
            return;
        }
        let frame = w.node(bar, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).pad(4.0).gap(8.0), Visual { fill: rgba(236, 238, 244, 255), ..Visual::NONE });
        let field = w.field(frame, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), Visual { fill: rgba(255, 255, 255, 255), radius: 3.0, ..Visual::NONE }, ink, FieldBinding::Local, false);
        w.semantics(field, Semantics { role: Role::TextInput, name: Some("Find".into()), ..Default::default() });
        let waiting = w.untrack(|w| w.peek(find.found)).map(|f| f.0).unwrap_or_else(|| Arc::from(""));
        if !waiting.is_empty() {
            w.set_field_text(field, &waiting);
        }
        w.set(find.field, field);
        w.set_focus(Some(field));
        let count = w.bound_label(frame, LayoutStyle::default(), TextStyle { colour: rgba(96, 102, 116, 255), ..ink }, move |w| {
            let (needle, m) = w.get(find.found);
            Arc::from(match (needle.is_empty(), m.len()) {
                (true, _) => String::new(),
                (false, 0) => "No matches".to_string(),
                (false, n) if n >= MAX_MATCHES => format!("{MAX_MATCHES}+ matches"),
                (false, 1) => "1 match".to_string(),
                (false, n) => format!("{n} matches"),
            })
        });
        w.semantics(count, Semantics { role: Role::Label, live: Some(lince_content::rows::Live::Polite), ..Default::default() });
        // A search per needle typed, on a worker over a snapshot; the newest wins.
        let job: Rc<std::cell::Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
        let d = doc.clone();
        w.effect(move |w| {
            let Some((needle, _)) = w.field_value(field) else {
                return;
            };
            if let Some(j) = job.take() {
                w.cancel_job(j);
            }
            let rope = d.borrow().rope.clone();
            let n2 = needle.clone();
            let j2 = job.clone();
            let id = w.job(move || search(&rope, &n2), move |w: &mut World, m: Vec<usize>| {
                j2.set(None);
                w.set(find.found, (needle, Arc::from(m)));
            });
            job.set(Some(id));
        });
        let (d1, d2) = (doc.clone(), doc.clone());
        if let Some(f) = w.fields.get_mut(&field) {
            f.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| find.step(w, &d1, item, true))));
        }
        let h = w.rows.handlers.entry(field).or_default();
        h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
            use lince_content::vocab::Mods;
            match ks {
                keysym::ESCAPE => {
                    w.set(find.open, false);
                    w.set_focus(Some(view));
                    true
                }
                keysym::RETURN if mods.has(Mods::SHIFT) => {
                    find.step(w, &d2, item, false);
                    true
                }
                keysym::F3 => {
                    find.step(w, &d2, item, !mods.has(Mods::SHIFT));
                    true
                }
                _ => false,
            }
        }));
    });
}

/// Asks for line `i` in colour: the lines around it are lexed on a worker.
fn want_colours(w: &mut World, doc: &Rc<RefCell<Doc>>, i: usize) {
    {
        let mut d = doc.borrow_mut();
        let r = i.saturating_sub(32)..i + 64;
        d.wanted = Some(match d.wanted.take() {
            Some(o) => o.start.min(r.start)..o.end.max(r.end),
            None => r,
        });
    }
    lex(w, doc);
}

/// One lexing job at a time per document: it takes the edits so far and the lines wanted, and
/// its colours land a frame later; what piled up meanwhile goes in the next one.
fn lex(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    let (rope, edits, wanted, lexer, revision) = {
        let mut d = doc.borrow_mut();
        if d.lexing || d.syntax == Syntax::Plain || (d.edits.is_empty() && d.wanted.is_none()) {
            return;
        }
        let Some(wanted) = d.wanted.take().or_else(|| d.views.first().map(|_| 0..0)) else {
            return;
        };
        d.lexing = true;
        (d.rope.clone(), std::mem::take(&mut d.edits), wanted, d.lexer.clone(), d.revision)
    };
    let doc = doc.clone();
    w.job(
        move || {
            let Ok(mut lx) = lexer.lock() else {
                return Vec::new();
            };
            for (first, removed, inserted) in edits {
                lx.edit(&rope, first, removed, inserted);
            }
            lx.spans(&rope, wanted)
        },
        move |w: &mut World, spans: Vec<(u32, Option<Spans>)>| {
            let (views, count) = {
                let mut d = doc.borrow_mut();
                d.lexing = false;
                // Colours worked out for an older text are still right for lines no edit
                // touched since; those an edit touched are asked for again when they show.
                let stale = d.revision != revision;
                let mut changed = Vec::new();
                for (i, s) in spans {
                    if stale {
                        continue;
                    }
                    if d.colours.get(&i) != Some(&s) {
                        d.colours.insert(i, s);
                        changed.push(i);
                    }
                }
                let views: Vec<NodeIdx> = d.views.iter().map(|v| v.node).filter(|n| *n != NIL).collect();
                (views.into_iter().map(|v| (v, changed.clone())).collect::<Vec<_>>(), d.rope.len_lines() as u32)
            };
            for (v, changed) in views {
                for r in runs(&changed) {
                    w.code_edit(v, r.start, r.len() as u32, r.len() as u32, count);
                }
            }
            lex(w, &doc);
        },
    );
}

/// Consecutive numbers as ranges.
fn runs(v: &[u32]) -> Vec<Range<u32>> {
    let mut s: Vec<u32> = v.to_vec();
    s.sort_unstable();
    let mut out: Vec<Range<u32>> = Vec::new();
    for x in s {
        match out.last_mut() {
            Some(r) if r.end == x => r.end += 1,
            _ => out.push(x..x + 1),
        }
    }
    out
}

/// Replaces chars `range` by `text` in the document, as one undo step (typing joins the step
/// before it), tells every view which lines changed and moves the carets after the edit.
fn edit(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, range: Range<usize>, text: &str, record: bool) {
    let (first, removed, inserted, count, views) = {
        let mut d = doc.borrow_mut();
        let len = d.rope.len_chars();
        let range = range.start.min(len)..range.end.min(len);
        let first = d.rope.char_to_line(range.start);
        let removed_lines = d.rope.char_to_line(range.end) - first + 1;
        let removed: String = d.rope.slice(range.clone()).to_string();
        d.rope.remove(range.clone());
        d.rope.insert(range.start, text);
        let inserted_chars = text.chars().count();
        let inserted_lines = text.matches('\n').count() + 1;
        d.revision += 1;
        let caret_before = d.view(item).map_or(range.start, |v| v.caret.at);
        let caret_after = range.start + inserted_chars;
        if record {
            d.redo.clear();
            let joined = match d.undo.last_mut() {
                // Typing: a run of inserts without a line break is one step.
                Some(s) if removed.is_empty() && !text.contains('\n') && s.removed.is_empty() && !s.inserted.contains('\n') && s.at + s.inserted.chars().count() == range.start => {
                    s.inserted.push_str(text);
                    s.caret_after = caret_after;
                    true
                }
                _ => false,
            };
            if !joined {
                d.undo.push(Step { at: range.start, removed: removed.clone(), inserted: text.to_string(), caret_before, caret_after });
                if d.undo.len() > MAX_UNDO {
                    d.undo.remove(0);
                }
            }
        }
        // Every caret after the edit moves with the text; this view's goes after the insert.
        let delta = inserted_chars as isize - (range.end - range.start) as isize;
        for v in d.views.iter_mut() {
            if v.item == item {
                v.caret = Caret { at: caret_after, anchor: None, goal: None };
            } else if v.caret.at >= range.end {
                v.caret.at = (v.caret.at as isize + delta).max(0) as usize;
                v.caret.anchor = None;
            } else if v.caret.at > range.start {
                v.caret.at = range.start;
                v.caret.anchor = None;
            }
        }
        // The colours of the lines from the edit on move with them; the edited lines lose theirs.
        let mut moved: FxHashMap<u32, Option<Spans>> = FxHashMap::default();
        let shift = inserted_lines as i64 - removed_lines as i64;
        for (k, s) in d.colours.drain() {
            let k = k as usize;
            if k < first {
                moved.insert(k as u32, s);
            } else if k >= first + removed_lines {
                moved.insert((k as i64 + shift) as u32, s);
            }
        }
        d.colours = moved;
        d.edits.push((first, removed_lines, inserted_lines));
        let views: Vec<(ItemId, NodeIdx)> = d.views.iter().filter(|v| v.node != NIL).map(|v| (v.item, v.node)).collect();
        (first as u32, removed_lines as u32, inserted_lines as u32, d.rope.len_lines() as u32, views)
    };
    for (it, v) in views {
        w.code_edit(v, first, removed, inserted, count);
        show_marks(w, doc, it);
    }
    reveal(w, doc, item);
    lex(w, doc);
}

/// Draws a view's caret and selection.
/// Marks the lines the check of an effect's program found something on (stage DS-83): those lines
/// and the ones marked before are drawn again, and the line under the text says the first finding
/// (and how many more), or nothing when it passed.
fn mark_findings(w: &mut World, doc: &Rc<RefCell<Doc>>, found: &[lince_content::vocab::EffectDiagnostic]) {
    let (views, count, lines, status, said) = {
        let mut d = doc.borrow_mut();
        let old: Vec<u32> = d.findings.iter().map(|f| f.0).collect();
        d.findings = found.iter().filter_map(|f| f.line.map(|l| (l.saturating_sub(1), Arc::from(&*f.message)))).collect();
        let mut lines: Vec<u32> = old.into_iter().chain(d.findings.iter().map(|f| f.0)).collect();
        lines.sort_unstable();
        lines.dedup();
        let said: Option<Arc<str>> = found.first().map(|f| {
            let at = match (f.line, f.column) {
                (Some(l), Some(c)) => format!("Line {l}, column {c}: "),
                (Some(l), None) => format!("Line {l}: "),
                _ => String::new(),
            };
            let more = if found.len() > 1 { format!(" ({} more)", found.len() - 1) } else { String::new() };
            Arc::from(format!("{at}{}{more}", f.message))
        });
        let views: Vec<NodeIdx> = d.views.iter().map(|v| v.node).filter(|n| *n != NIL).collect();
        (views, d.rope.len_lines() as u32, lines, d.status, said)
    };
    for v in views {
        for r in runs(&lines) {
            w.code_edit(v, r.start, r.len() as u32, r.len() as u32, count);
        }
    }
    if let Some(s) = status {
        w.set(s, said);
    }
}

fn show_marks(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId) {
    let marks = {
        let d = doc.borrow();
        let Some(v) = d.view(item) else {
            return;
        };
        if v.node == NIL {
            return;
        }
        let caret = d.line_col(v.caret.at);
        (v.node, CodeMarks { caret: Some(caret), anchor: v.caret.anchor.map(|a| d.line_col(a)) })
    };
    w.code_set_marks(marks.0, marks.1);
}

/// Columns kept in view on either side of the caret when the view scrolls sideways.
pub const COL_MARGIN: u32 = 4;

/// Scrolls the view so the caret shows: its line (the Stage scrolls the list), and its column
/// (the columns the view lays out move, C-87).
fn reveal(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId) {
    let (node, line, col) = {
        let d = doc.borrow();
        let Some(v) = d.view(item) else {
            return;
        };
        let (line, col) = d.line_col(v.caret.at);
        (v.node, line, col)
    };
    if node != NIL {
        w.code_reveal(node, line);
        w.code_reveal_col(node, col, COL_MARGIN);
    }
}

fn set_caret(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, at: usize, extend: bool, goal: Option<u32>) {
    {
        let mut d = doc.borrow_mut();
        let len = d.rope.len_chars();
        let Some(v) = d.view_mut(item) else {
            return;
        };
        let anchor = if extend { v.caret.anchor.or(Some(v.caret.at)) } else { None };
        v.caret = Caret { at: at.min(len), anchor, goal };
    }
    show_marks(w, doc, item);
    reveal(w, doc, item);
}

fn press(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, line: u32, col: u32, clicks: u8, shift: bool) {
    let at = doc.borrow().char_at(line, col);
    if clicks >= 2 {
        // A word: the run of word characters around the press.
        let (a, b) = {
            let d = doc.borrow();
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            let mut a = at;
            while a > 0 && is_word(d.rope.char(a - 1)) {
                a -= 1;
            }
            let mut b = at;
            while b < d.rope.len_chars() && is_word(d.rope.char(b)) {
                b += 1;
            }
            (a, b)
        };
        set_caret(w, doc, item, a, false, None);
        set_caret(w, doc, item, b, true, None);
        return;
    }
    set_caret(w, doc, item, at, shift, None);
}

/// Typed or pasted text at the caret, replacing the selection.
fn insert(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, text: &str) {
    let Some(c) = doc.borrow().view(item).map(|v| v.caret) else {
        return;
    };
    let range = c.selection().unwrap_or(c.at..c.at);
    let text = text.replace("\r\n", "\n");
    edit(w, doc, item, range, &text, true);
}

fn undo(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, redo: bool) {
    let step = {
        let mut d = doc.borrow_mut();
        if redo { d.redo.pop() } else { d.undo.pop() }
    };
    let Some(s) = step else {
        return;
    };
    if redo {
        let n = s.removed.chars().count();
        edit(w, doc, item, s.at..s.at + n, &s.inserted, false);
        set_caret(w, doc, item, s.caret_after, false, None);
        doc.borrow_mut().undo.push(s);
    } else {
        let n = s.inserted.chars().count();
        edit(w, doc, item, s.at..s.at + n, &s.removed, false);
        set_caret(w, doc, item, s.caret_before, false, None);
        doc.borrow_mut().redo.push(s);
    }
}

/// The editor's keys (text comes through the text handler).
fn key(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, ks: u32, mods: lince_content::vocab::Mods) -> bool {
    use lince_content::vocab::Mods;
    let shift = mods.has(Mods::SHIFT);
    let ctrl = mods.has(Mods::CTRL);
    let Some(c) = doc.borrow().view(item).map(|v| v.caret) else {
        return false;
    };
    let (line, col) = doc.borrow().line_col(c.at);
    let page = {
        let d = doc.borrow();
        let node = d.view(item).map_or(NIL, |v| v.node);
        let h = w.code_views.get(&node).map_or(20.0, |v| v.line_h);
        let vh = if node == NIL { 600.0 } else { w.rows.lbox[node as usize].h };
        ((vh / h) as u32).saturating_sub(1).max(1)
    };
    match ks {
        keysym::LEFT if !shift && c.selection().is_some() => set_caret(w, doc, item, c.selection().map_or(c.at, |r| r.start), false, None),
        keysym::RIGHT if !shift && c.selection().is_some() => set_caret(w, doc, item, c.selection().map_or(c.at, |r| r.end), false, None),
        keysym::LEFT => {
            let at = if ctrl { word_left(&doc.borrow().rope, c.at) } else { c.at.saturating_sub(1) };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::RIGHT => {
            let at = if ctrl { word_right(&doc.borrow().rope, c.at) } else { c.at + 1 };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::UP | keysym::DOWN | keysym::PAGE_UP | keysym::PAGE_DOWN => {
            let goal = c.goal.unwrap_or(col);
            let last = doc.borrow().rope.len_lines().saturating_sub(1) as u32;
            let to = match ks {
                keysym::UP => line.checked_sub(1),
                keysym::DOWN => (line < last).then_some(line + 1),
                keysym::PAGE_UP => Some(line.saturating_sub(page)),
                _ => Some((line + page).min(last)),
            };
            let at = match to {
                Some(l) => doc.borrow().char_at(l, goal),
                None if ks == keysym::UP => 0,
                None => doc.borrow().rope.len_chars(),
            };
            set_caret(w, doc, item, at, shift, Some(goal));
        }
        keysym::HOME => {
            let at = if ctrl {
                0
            } else {
                // The first non-blank character, or the start if the caret is there already.
                let d = doc.borrow();
                let start = d.rope.line_to_char(line as usize);
                let text = line_text(&d.rope, line as usize);
                let indent = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                if c.at == start + indent { start } else { start + indent }
            };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::END => {
            let at = if ctrl { doc.borrow().rope.len_chars() } else { doc.borrow().line_end(line as usize) };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::BACKSPACE => {
            let range = c.selection().unwrap_or(if ctrl { word_left(&doc.borrow().rope, c.at)..c.at } else { c.at.saturating_sub(1)..c.at });
            if !range.is_empty() {
                edit(w, doc, item, range, "", true);
            }
        }
        keysym::DELETE => {
            let len = doc.borrow().rope.len_chars();
            let range = c.selection().unwrap_or(c.at..(c.at + 1).min(len));
            if !range.is_empty() {
                edit(w, doc, item, range, "", true);
            }
        }
        keysym::RETURN => {
            // A line break keeps the line's indentation.
            let indent: String = line_text(&doc.borrow().rope, line as usize).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            insert(w, doc, item, &format!("\n{indent}"));
        }
        keysym::TAB if !ctrl => insert(w, doc, item, "\t"),
        keysym::LOWER_A if ctrl => {
            let len = doc.borrow().rope.len_chars();
            set_caret(w, doc, item, 0, false, None);
            set_caret(w, doc, item, len, true, None);
        }
        keysym::LOWER_C | keysym::LOWER_X if ctrl => {
            if let Some(r) = c.selection() {
                let t = doc.borrow().rope.slice(r.clone()).to_string();
                w.copy_text(&t);
                if ks == keysym::LOWER_X {
                    edit(w, doc, item, r, "", true);
                }
            }
        }
        keysym::LOWER_V if ctrl => w.paste(item),
        keysym::LOWER_Z if ctrl && !shift => undo(w, doc, item, false),
        keysym::UPPER_Z | keysym::LOWER_Z if ctrl => undo(w, doc, item, true),
        keysym::LOWER_Y if ctrl => undo(w, doc, item, true),
        _ => return false,
    }
    true
}

fn word_left(rope: &Rope, at: usize) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut a = at;
    while a > 0 && !is_word(rope.char(a - 1)) {
        a -= 1;
    }
    while a > 0 && is_word(rope.char(a - 1)) {
        a -= 1;
    }
    a
}

fn word_right(rope: &Rope, at: usize) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let len = rope.len_chars();
    let mut b = at;
    while b < len && !is_word(rope.char(b)) {
        b += 1;
    }
    while b < len && is_word(rope.char(b)) {
        b += 1;
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(line: &str, state: LineState) -> (Vec<(Range<usize>, Token)>, LineState) {
        let mut out = Vec::new();
        let s = lex_line(Syntax::Rust, line, state, &mut out);
        (out, s)
    }

    #[test]
    fn the_lexer_finds_the_four_classes_and_carries_comments_and_strings_over_lines() {
        let (t, s) = tokens("fn main() { let x = 42; // done", LineState::Code);
        assert_eq!(s, LineState::Code);
        assert_eq!(t, vec![(0..2, Token::Keyword), (12..15, Token::Keyword), (20..22, Token::Number), (24..31, Token::Comment)]);
        let (t, s) = tokens("let s = \"open /* not a comment", LineState::Code);
        assert_eq!(s, LineState::Str);
        assert_eq!(t.last().unwrap().1, Token::Str);
        let (t, s) = tokens("still\" ; /* a /* nested */ comment", LineState::Str);
        assert_eq!(s, LineState::Comment(1));
        assert_eq!(t[0], (0..6, Token::Str));
        let (_, s) = tokens("ends */ fn", LineState::Comment(1));
        assert_eq!(s, LineState::Code);
        // A lifetime is not a character.
        let (t, _) = tokens("fn f<'a>(c: char) { 'x' }", LineState::Code);
        assert!(t.iter().any(|(r, k)| *k == Token::Str && *r == (20..23)), "{t:?}");
        assert!(!t.iter().any(|(r, k)| *k == Token::Str && r.start == 5), "{t:?}");
    }

    #[test]
    fn an_edit_relexes_until_the_states_agree_again() {
        let mut text = String::new();
        for i in 0..1000 {
            text.push_str(&format!("let v{i} = {i};\n"));
        }
        let mut rope = Rope::from_str(&text);
        let mut lx = LexCache::new(Syntax::Rust);
        let _ = lx.spans(&rope, 990..1000);
        let lexed = lx.lexed;
        // A keystroke inside line 10 lexes about one line.
        let at = rope.line_to_char(10) + 4;
        rope.insert(at, "x");
        lx.edit(&rope, 10, 1, 1);
        assert!(lx.lexed - lexed <= 2, "{} lines lexed for one keystroke", lx.lexed - lexed);
        // Opening a block comment at line 10 changes every state after it.
        let at = rope.line_to_char(10);
        rope.insert(at, "/*");
        let lexed = lx.lexed;
        lx.edit(&rope, 10, 1, 1);
        assert!(lx.lexed - lexed >= 980);
        let s = lx.spans(&rope, 500..501);
        assert_eq!(s[0].1.as_ref().map(|v| v[0].1), Some(Token::Comment.colour()));
    }
}
