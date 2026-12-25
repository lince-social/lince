use lince_content::bus::{FieldId, RecordId};
use lince_content::code::{CodeDef, CodeMarks, LineFn};
use lince_content::reactive::{Host, RtExt};
use lince_content::rows::{Action, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::keys::keysym;
use lince_content::text::{Spans, mono_byte, mono_col};
use lince_content::vocab::{FileGrant, ItemId};
use lince_content::world::{Builder, FieldBinding, ShellEvent, World};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Syntax {
    #[default]
    Plain,
    Rust,
    C,
    Hash,
    Lingua,
}

impl Syntax {
    pub fn for_name(name: &str) -> Syntax {
        match name.rsplit_once('.').map(|(_, e)| e) {
            Some("rs") => Syntax::Rust,
            Some("lingua") => Syntax::Lingua,
            Some(
                "c" | "h" | "cpp" | "hpp" | "cc" | "js" | "jsx" | "mjs" | "ts" | "tsx" | "json",
            ) => Syntax::C,
            Some("nix" | "sh" | "bash" | "py" | "toml") => Syntax::Hash,
            _ => Syntax::Plain,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Str,
    Comment,
    Number,
}

impl Token {
    pub fn colour(self, light: bool) -> u32 {
        use lince_controls::theme::{SYNTAX_DARK, SYNTAX_LIGHT};
        let set = if light { &SYNTAX_LIGHT } else { &SYNTAX_DARK };
        match self {
            Token::Keyword => set.keyword,
            Token::Str => set.string,
            Token::Number => set.number,
            Token::Comment => set.comment,
        }
    }
}

pub fn light_background(ink: u32) -> bool {
    lince_controls::theme::light_background(ink)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineState {
    #[default]
    Code,
    Comment(u8),
    Str,
}

pub const LINGUA_WORDS: &[&str] = &[
    "let",
    "if",
    "else",
    "for",
    "in",
    "and",
    "or",
    "true",
    "false",
    "null",
    "is",
    "print",
    "dir",
    "record",
    "records",
    "quantity",
    "head",
    "body",
    "slug",
    "property",
    "frequency",
    "karma",
    "declaration",
    "rule",
    "extension",
    "query",
    "str",
    "get",
    "push",
    "len",
];

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

const OTHER_KEYWORDS: &[&str] = &[
    "assert", "async", "await", "break", "case", "catch", "class", "const", "continue", "def",
    "do", "done", "elif", "else", "enum", "export", "false", "fi", "for", "from", "function", "if",
    "import", "in", "inherit", "let", "new", "None", "null", "rec", "return", "static", "struct",
    "switch", "then", "true", "try", "var", "while", "with",
];

pub fn lex_line(
    syntax: Syntax,
    line: &str,
    mut state: LineState,
    out: &mut Vec<(Range<usize>, Token)>,
) -> LineState {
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
                state = if d == 0 {
                    LineState::Code
                } else {
                    LineState::Comment(d)
                };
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
                state = if closed {
                    LineState::Code
                } else {
                    LineState::Str
                };
            }
            LineState::Code => {
                let c = b[i];
                if syntax == Syntax::Lingua && matches!(c, b'@' | b'#') {
                    let start = i;
                    i += 1;
                    if b.get(i)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c >= 128)
                    {
                        while i < b.len()
                            && (b[i].is_ascii_alphanumeric()
                                || b[i] >= 128
                                || matches!(b[i], b'-' | b'_' | b'.' | b'/'))
                        {
                            i += 1;
                        }
                    }
                    out.push((start..i, Token::Keyword));
                } else if syntax == Syntax::Hash && c == b'#' {
                    out.push((i..b.len(), Token::Comment));
                    i = b.len();
                } else if syntax != Syntax::Rust && matches!(c, b'"' | b'\'' | b'`') {
                    let start = i;
                    i += 1;
                    while i < b.len() {
                        if b[i] == b'\\' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        if b[i - 1] == c {
                            break;
                        }
                    }
                    i = i.min(b.len());
                    out.push((start..i, Token::Str));
                } else if syntax == Syntax::Hash && c == b'/' {
                    i += 1;
                } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
                    out.push((i..b.len(), Token::Comment));
                    i = b.len();
                } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
                    state = LineState::Comment(1);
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
                    let close = b[i + 1..]
                        .iter()
                        .take(4)
                        .position(|&x| x == b'\'')
                        .map(|p| i + 1 + p);
                    match close {
                        Some(e)
                            if e > i + 1
                                && (e == i + 2
                                    || b[i + 1] == b'\\'
                                    || !line.is_char_boundary(i + 2)) =>
                        {
                            out.push((i..e + 1, Token::Str));
                            i = e + 1;
                        }
                        _ => i += 1,
                    }
                } else if c.is_ascii_digit() {
                    let start = i;
                    while i < b.len()
                        && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.')
                    {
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
                    let words = if syntax == Syntax::Rust {
                        KEYWORDS
                    } else if syntax == Syntax::Lingua {
                        LINGUA_WORDS
                    } else {
                        OTHER_KEYWORDS
                    };
                    if words.contains(&&line[start..i]) {
                        out.push((start..i, Token::Keyword));
                    }
                } else {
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
    if d == 0 {
        LineState::Code
    } else {
        LineState::Comment(d)
    }
}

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

#[derive(Debug, Default)]
pub struct LexCache {
    syntax: Syntax,
    states: Vec<LineState>,
    pub light: bool,
    pub lexed: u64,
}

impl LexCache {
    pub fn new(syntax: Syntax) -> LexCache {
        LexCache {
            syntax,
            states: vec![LineState::Code],
            light: false,
            lexed: 0,
        }
    }

    pub fn edit(&mut self, rope: &Rope, first: usize, removed: usize, inserted: usize) {
        let n = self.states.len();
        if first >= n {
            return;
        }
        let lo = (first + 1).min(n);
        let hi = (first + removed.max(1)).min(n);
        self.states.splice(
            lo..hi,
            std::iter::repeat_n(LineState::Code, inserted.saturating_sub(1)),
        );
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

    pub fn spans(&mut self, rope: &Rope, lines: Range<usize>) -> Vec<(u32, Option<Spans>)> {
        let lines = lines.start.min(rope.len_lines())..lines.end.min(rope.len_lines());
        self.extend(rope, lines.end);
        let mut out = Vec::with_capacity(lines.len());
        let mut tokens = Vec::new();
        for i in lines {
            lex_line(
                self.syntax,
                &line_text(rope, i),
                self.states[i],
                &mut tokens,
            );
            self.lexed += 1;
            let spans: Option<Spans> = (!tokens.is_empty()).then(|| {
                tokens
                    .iter()
                    .map(|(r, t)| (r.clone(), t.colour(self.light)))
                    .collect::<Vec<_>>()
                    .into()
            });
            out.push((i as u32, spans));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    caret_before: usize,
    caret_after: usize,
}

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

struct View {
    item: ItemId,
    node: NodeIdx,
    caret: Caret,
    find: Option<Finder>,
}

pub struct Doc {
    body: Option<(RecordId, FieldId)>,
    pub rope: Rope,
    pub tab: u8,
    undo: Vec<Step>,
    redo: Vec<Step>,
    pub revision: u64,
    syntax: Syntax,
    colours: FxHashMap<u32, Option<Spans>>,
    lexer: Arc<Mutex<LexCache>>,
    edits: Vec<(usize, usize, usize)>,
    wanted: Option<Range<usize>>,
    lexing: bool,
    light: bool,
    views: Vec<View>,
    pub file: Option<Arc<str>>,
    disk: Option<u64>,
    saving: Option<(lince_content::bus::MutationId, u64)>,
    status: Option<lince_content::reactive::Signal<Option<Arc<str>>>>,
    findings: Vec<(u32, Arc<str>)>,
    key: Option<Arc<str>>,
    saved: Rope,
    conflict: bool,
    pulse: Option<lince_content::reactive::Signal<u64>>,
    beats: u64,
    saves: u64,
    loading: bool,
}

pub const FINDING: u32 = lince_content::theme::colour(lince_content::theme::slot::ERROR);

pub fn effect_doc(effect: u64) -> Arc<str> {
    Arc::from(format!("effect:{effect}"))
}

pub const SAVE_DOCUMENT: &str = "save-document";

#[derive(Clone, Debug, PartialEq)]
pub struct SaveDocument {
    pub key: Arc<str>,
    pub text: Arc<str>,
}

pub fn set_status(w: &mut World, docs: &DocStore, key: &str, text: Option<Arc<str>>) {
    let status = docs.doc(key).and_then(|d| d.borrow().status);
    if let Some(s) = status {
        w.set(s, text);
    }
}

pub fn saved(w: &mut World, docs: &DocStore, key: &str, result: Result<(), Arc<str>>) {
    let message = match result {
        Ok(()) => Arc::from("Saved"),
        Err(why) => Arc::from(format!("Not saved: {why}")),
    };
    set_status(w, docs, key, Some(message));
}

fn effect_of(doc: &str) -> Option<u64> {
    doc.strip_prefix("effect:").and_then(|s| s.parse().ok())
}

pub const MAX_UNDO: usize = 10_000;

impl Doc {
    pub fn syntax(&self) -> Syntax {
        self.syntax
    }

    pub fn shown_in(&self, item: ItemId) -> bool {
        self.views.iter().any(|v| v.item == item && v.node != NIL)
    }

    pub fn new(text: &str, syntax: Syntax, tab: u8) -> Rc<RefCell<Doc>> {
        let rope = Rope::from_str(text);
        Rc::new(RefCell::new(Doc {
            body: None,
            rope: rope.clone(),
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
            light: false,
            views: Vec::new(),
            file: None,
            disk: None,
            saving: None,
            status: None,
            findings: Vec::new(),
            key: None,
            saved: rope,
            conflict: false,
            pulse: None,
            beats: 0,
            saves: 0,
            loading: false,
        }))
    }

    pub fn dirty(&self) -> bool {
        self.rope != self.saved
    }

    pub fn conflict(&self) -> bool {
        self.conflict
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn saves(&self) -> u64 {
        self.saves
    }

    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub fn status_signal(&self) -> Option<lince_content::reactive::Signal<Option<Arc<str>>>> {
        self.status
    }

    pub fn selection(&self, item: ItemId) -> Option<Range<usize>> {
        self.view(item).and_then(|v| v.caret.selection())
    }

    pub fn view_node(&self, item: ItemId) -> Option<NodeIdx> {
        self.view(item).map(|v| v.node).filter(|n| *n != NIL)
    }

    pub fn disk_stamp(&self) -> Option<u64> {
        self.disk
    }

    pub fn leave(&mut self, item: ItemId) {
        self.views.retain(|v| v.item != item);
    }

    pub fn others(&self, item: ItemId) -> bool {
        self.views.iter().any(|v| v.item != item)
    }

    pub fn marks(&self) -> &[(u32, Arc<str>)] {
        &self.findings
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    fn view(&self, item: ItemId) -> Option<&View> {
        self.views.iter().find(|v| v.item == item)
    }

    pub fn caret(&self, item: ItemId) -> Option<Caret> {
        self.view(item).map(|v| v.caret)
    }

    fn view_mut(&mut self, item: ItemId) -> Option<&mut View> {
        self.views.iter_mut().find(|v| v.item == item)
    }

    pub fn line_col(&self, at: usize) -> (u32, u32) {
        let at = at.min(self.rope.len_chars());
        let line = self.rope.char_to_line(at);
        let start = self.rope.line_to_char(line);
        let ls = self.rope.line(line);
        let b = ls.char_to_byte(at - start);
        (
            line as u32,
            mono_col(&line_text(&self.rope, line), b, self.tab),
        )
    }

    pub fn char_at(&self, line: u32, col: u32) -> usize {
        let line = (line as usize).min(self.rope.len_lines().saturating_sub(1));
        let text = line_text(&self.rope, line);
        let b = mono_byte(&text, col, self.tab);
        self.rope.line_to_char(line) + text[..b].chars().count()
    }

    fn line_end(&self, line: usize) -> usize {
        self.rope.line_to_char(line) + line_text(&self.rope, line).chars().count()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditorDef {
    pub doc: Arc<str>,
    pub text: Arc<str>,
    pub syntax: Syntax,
    pub tab: u8,
    pub face: u16,
    pub size: f32,
}

#[derive(Default)]
pub struct DocStore {
    bodies: RefCell<FxHashMap<(RecordId, FieldId), std::rc::Weak<RefCell<Doc>>>>,
    docs: RefCell<FxHashMap<Arc<str>, Rc<RefCell<Doc>>>>,
    picked: RefCell<FxHashMap<ItemId, EditorDef>>,
}

pub fn is_file_source(doc: &str) -> bool {
    doc.starts_with("file:") || doc.starts_with("files/")
}

pub const PROJECT_MEMBER: &str = "ailuros:";

pub fn is_project_member(doc: &str) -> bool {
    doc.len() <= 4096
        && !doc.contains('\0')
        && doc
            .strip_prefix(PROJECT_MEMBER)
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(project, path)| !project.is_empty() && !path.is_empty())
}

pub struct OwnDocuments(pub Rc<dyn Fn(&mut World, &str) -> Option<Result<String, String>>>);

impl std::fmt::Debug for DocStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocStore")
            .field("docs", &self.docs.borrow().len())
            .finish()
    }
}

impl DocStore {
    pub fn body(
        &self,
        w: &mut World,
        record: RecordId,
        field: FieldId,
        syntax: Syntax,
    ) -> Rc<RefCell<Doc>> {
        let key = (record, field);
        let mut bodies = self.bodies.borrow_mut();
        bodies.retain(|_, doc| doc.strong_count() > 0);
        let doc = bodies
            .get(&key)
            .and_then(std::rc::Weak::upgrade)
            .filter(|doc| doc.borrow().syntax == syntax)
            .unwrap_or_else(|| {
                let doc = Doc::new(&w.store.peek(record, field).display(), syntax, 2);
                doc.borrow_mut().body = Some(key);
                bodies.insert(key, Rc::downgrade(&doc));
                doc
            });
        let follower = doc.clone();
        w.effect(move |w| {
            let text = w.cell(record, field).display();
            w.untrack(|w| follow_body(w, &follower, &text));
        });
        doc
    }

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

    pub fn doc(&self, key: &str) -> Option<Rc<RefCell<Doc>>> {
        self.docs.borrow().get(key).cloned()
    }

    pub fn picked(&self, item: ItemId) -> Option<EditorDef> {
        self.picked.borrow().get(&item).cloned()
    }

    pub fn forget(&self, item: ItemId) {
        self.picked.borrow_mut().remove(&item);
    }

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
            d.loading = true;
            w.set(status, Some(Arc::from("Opening…")));
        }
        self.docs.borrow_mut().insert(def.doc.clone(), doc.clone());
        let id = w.fetch(&file, MAX_FILE);
        let d2 = doc.clone();
        let root = w.rt().root();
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
                d2.borrow_mut().loading = false;
                let status = d2.borrow().status;
                let message = match got {
                    Ok(bytes) => match std::str::from_utf8(&bytes) {
                        Ok(text) => {
                            let text = text.to_string();
                            w.untrack(|w| load(w, &d2, &text));
                            if bytes.len() > 1 << 20 {
                                let d3 = d2.clone();
                                let b = bytes.clone();
                                w.job(
                                    move || lince_content::bus::file_stamp(&b),
                                    move |_w: &mut World, h: u64| d3.borrow_mut().disk = Some(h),
                                );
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
                beat(w, &d2);
            });
        });
        doc
    }

    pub fn open_own(&self, w: &mut World, def: &EditorDef) -> Rc<RefCell<Doc>> {
        if let Some(d) = self.docs.borrow().get(&def.doc) {
            return d.clone();
        }
        let doc = Doc::new("", def.syntax, def.tab);
        let status = {
            let root = w.rt().root();
            let status = w.within(root, |w| w.signal(None));
            let mut d = doc.borrow_mut();
            d.key = Some(def.doc.clone());
            d.status = Some(status);
            d.loading = true;
            status
        };
        w.set(status, Some(Arc::from("Opening…")));
        self.docs.borrow_mut().insert(def.doc.clone(), doc.clone());
        let owner = w.ext::<OwnDocuments>();
        match owner.and_then(|owner| (owner.0)(w, &*def.doc)) {
            Some(Ok(text)) => fill(w, &doc, &text),
            Some(Err(why)) => w.set(status, Some(Arc::from(why))),
            None => {}
        }
        doc
    }

    pub fn own(&self, prefix: &str) -> Vec<(Arc<str>, Rc<RefCell<Doc>>)> {
        self.docs
            .borrow()
            .iter()
            .filter(|(key, doc)| key.starts_with(prefix) && doc.borrow().file.is_none())
            .map(|(key, doc)| (key.clone(), doc.clone()))
            .collect()
    }

    pub fn pending_files(&self) -> Vec<Rc<RefCell<Doc>>> {
        self.docs
            .borrow()
            .values()
            .filter(|doc| {
                let doc = doc.borrow();
                doc.file.is_some() && (doc.dirty() || doc.saving())
            })
            .cloned()
            .collect()
    }

    pub fn relocate(&self, from: &str, to: &str) {
        let paths: Vec<_> = self
            .docs
            .borrow()
            .keys()
            .filter_map(|path| {
                let tail = path.strip_prefix(from)?;
                (tail.is_empty() || tail.starts_with('/'))
                    .then(|| (path.clone(), Arc::<str>::from(format!("{to}{tail}"))))
            })
            .collect();
        for (old, new) in paths {
            if self.doc(&new).is_none() {
                moved(self, &old, new);
            }
        }
    }

    pub fn close(&self, key: &str) {
        self.docs.borrow_mut().remove(key);
    }
}

pub fn moved(docs: &DocStore, from: &str, to: Arc<str>) {
    let Some(doc) = docs.docs.borrow_mut().remove(from) else {
        return;
    };
    {
        let mut d = doc.borrow_mut();
        if d.file.is_some() {
            d.file = Some(to.clone());
        }
        d.key = Some(to.clone());
    }
    for def in docs.picked.borrow_mut().values_mut() {
        if &*def.doc == from {
            def.doc = to.clone();
        }
    }
    docs.docs.borrow_mut().insert(to, doc);
}

pub const MAX_FILE: u64 = 64 << 20;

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
    {
        let mut d = doc.borrow_mut();
        d.saved = d.rope.clone();
        d.conflict = false;
    }
    beat(w, doc);
}

pub fn fill(w: &mut World, doc: &Rc<RefCell<Doc>>, text: &str) {
    load(w, doc, text);
    let status = {
        let mut d = doc.borrow_mut();
        d.loading = false;
        d.status
    };
    if let Some(s) = status {
        w.set(s, None);
    }
}

pub fn mark_saved(w: &mut World, doc: &Rc<RefCell<Doc>>, text: &str) {
    {
        let mut d = doc.borrow_mut();
        if d.rope.to_string() == text {
            d.saved = d.rope.clone();
            d.saves += 1;
        }
    }
    beat(w, doc);
}

pub fn pulse(w: &mut World, doc: &Rc<RefCell<Doc>>) -> lince_content::reactive::Signal<u64> {
    if let Some(p) = doc.borrow().pulse {
        return p;
    }
    let root = w.rt().root();
    let p = w.within(root, |w| w.signal(0u64));
    doc.borrow_mut().pulse = Some(p);
    p
}

fn beat(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    let p = {
        let mut d = doc.borrow_mut();
        d.beats += 1;
        d.pulse.map(|p| (p, d.beats))
    };
    if let Some((p, n)) = p {
        w.set(p, n);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub text: String,
    pub stamp: u64,
}

pub fn read_disk(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    then: impl FnOnce(&mut World, Result<Disk, Arc<str>>) + 'static,
) {
    let Some(file) = doc.borrow().file.clone() else {
        then(w, Err(Arc::from("This document has no file")));
        return;
    };
    let id = w.fetch(&file, MAX_FILE);
    let root = w.rt().root();
    let then = RefCell::new(Some(then));
    w.within(root, |w| {
        w.effect(move |w| {
            if then.borrow().is_none() {
                return;
            }
            let Some(got) = w.fetched(id) else {
                return;
            };
            let Some(then) = then.borrow_mut().take() else {
                return;
            };
            let disk = got.and_then(|bytes| match std::str::from_utf8(&bytes) {
                Ok(text) => Ok(Disk {
                    text: text.to_string(),
                    stamp: lince_content::bus::file_stamp(&bytes),
                }),
                Err(_) => Err(Arc::from("This file is not UTF-8 text")),
            });
            w.untrack(|w| then(w, disk));
        });
    });
}

pub fn mark_conflict(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    if !std::mem::replace(&mut doc.borrow_mut().conflict, true) {
        beat(w, doc);
    }
}

pub fn use_disk(w: &mut World, doc: &Rc<RefCell<Doc>>, disk: &Disk) {
    load(w, doc, &disk.text);
    let status = {
        let mut d = doc.borrow_mut();
        d.disk = Some(disk.stamp);
        d.undo.clear();
        d.redo.clear();
        d.status
    };
    if let Some(s) = status {
        w.set(s, None);
    }
}

pub fn keep_local(w: &mut World, doc: &Rc<RefCell<Doc>>, disk: &Disk) {
    {
        let mut d = doc.borrow_mut();
        d.disk = Some(disk.stamp);
        d.conflict = false;
    }
    save(w, doc);
}

pub fn save_as(
    w: &mut World,
    docs: &Rc<DocStore>,
    doc: &Rc<RefCell<Doc>>,
    source: Arc<str>,
    then: impl FnOnce(&mut World, Result<(), Arc<str>>) + 'static,
) {
    let (bytes, snapshot) = {
        let d = doc.borrow();
        (
            Arc::<[u8]>::from(d.rope.to_string().into_bytes()),
            d.rope.clone(),
        )
    };
    if bytes.len() as u64 > MAX_FILE {
        then(w, Err(Arc::from("The file is larger than 64 MiB")));
        return;
    }
    let id = w.save_file(&source, bytes, None);
    let (docs, doc) = (docs.clone(), doc.clone());
    w.on_saved(
        id,
        move |w: &mut World, outcome: lince_content::bus::SaveOutcome| {
            use lince_content::bus::SaveOutcome;
            match outcome {
                SaveOutcome::Accepted { hash } => {
                    let old = {
                        let mut d = doc.borrow_mut();
                        d.file = Some(source.clone());
                        d.disk = Some(hash);
                        d.saved = snapshot;
                        d.conflict = false;
                        d.saves += 1;
                        d.key.replace(source.clone())
                    };
                    if doc.borrow().status.is_none() {
                        let root = w.rt().root();
                        let s = w.within(root, |w| w.signal(None));
                        doc.borrow_mut().status = Some(s);
                    }
                    let mut map = docs.docs.borrow_mut();
                    if let Some(old) = old {
                        map.remove(&old);
                    }
                    map.insert(source.clone(), doc.clone());
                    drop(map);
                    beat(w, &doc);
                    then(w, Ok(()));
                }
                SaveOutcome::Changed(why)
                | SaveOutcome::Refused(why)
                | SaveOutcome::Failed(why) => then(w, Err(why)),
            }
        },
    );
}

pub fn save(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    let (file, bytes, expect, status) = {
        let d = doc.borrow();
        let Some(file) = d.file.clone() else {
            let Some(key) = d.key.clone() else {
                return;
            };
            if d.loading {
                let status = d.status;
                drop(d);
                if let Some(s) = status {
                    w.set(s, Some(Arc::from("Not saved: it is still opening")));
                }
                return;
            }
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
    let revision = doc.borrow().revision;
    let snapshot = doc.borrow().rope.clone();
    doc.borrow_mut().saving = Some((id, revision));
    if let Some(s) = status {
        w.set(s, Some(Arc::from(crate::look::tr(crate::look::Tr::Saving))));
    }
    let d2 = doc.clone();
    w.on_saved(
        id,
        move |w: &mut World, outcome: lince_content::bus::SaveOutcome| {
            use lince_content::bus::SaveOutcome;
            let mut d = d2.borrow_mut();
            if d.saving.is_some_and(|(i, _)| i == id) {
                d.saving = None;
            }
            let message: Arc<str> = match outcome {
                SaveOutcome::Accepted { hash } => {
                    d.disk = Some(hash);
                    d.saved = snapshot;
                    d.conflict = false;
                    d.saves += 1;
                    Arc::from("Saved")
                }
                SaveOutcome::Changed(why) => {
                    d.conflict = true;
                    Arc::from(format!("Not saved: {why}"))
                }
                SaveOutcome::Refused(why) | SaveOutcome::Failed(why) => {
                    Arc::from(format!("Not saved: {why}"))
                }
            };
            let status = d.status;
            drop(d);
            if let Some(s) = status {
                w.set(s, Some(message));
            }
            beat(w, &d2);
        },
    );
}

pub fn editor(doc: Rc<RefCell<Doc>>, face: u16, size: f32) -> Builder {
    editor_with(doc, face, size, None)
}

pub fn editor_in(def: EditorDef, docs: Rc<DocStore>) -> Builder {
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

pub type AsText = Rc<dyn Fn(&mut World)>;

pub struct GrantedFile(pub Rc<dyn Fn(&mut World, &FileGrant, AsText) -> bool>);

pub fn taken_elsewhere(w: &mut World, grant: &FileGrant, as_text: AsText) -> bool {
    match w.ext::<GrantedFile>() {
        Some(hook) => (hook.0)(w, grant, as_text),
        None => false,
    }
}

fn open_picked(
    w: &mut World,
    item: ItemId,
    def: &EditorDef,
    docs: &Rc<DocStore>,
    grant: &lince_content::vocab::FileGrant,
) {
    let source: Arc<str> = Arc::from(&*grant.source);
    let def = EditorDef {
        doc: source.clone(),
        text: Arc::from(""),
        syntax: Syntax::for_name(&grant.name),
        ..def.clone()
    };
    docs.open_file(w, &def, source);
    docs.picked.borrow_mut().insert(item, def.clone());
    w.set_builder(item, editor_in(def, docs.clone()));
}

fn editor_with(
    doc: Rc<RefCell<Doc>>,
    face: u16,
    size: f32,
    files: Option<(EditorDef, Rc<DocStore>)>,
) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let files = files.clone();
        let doc = doc.clone();
        let style = TextStyle {
            face,
            size,
            line_height: 1.4,
            colour: crate::look::INK,
        };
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
            on_press: Some(Rc::new(
                move |w: &mut World, view, line, col, clicks, mods| {
                    w.set_focus(Some(view));
                    press(
                        w,
                        &d3,
                        item,
                        line,
                        col,
                        clicks,
                        mods.has(lince_content::vocab::Mods::SHIFT),
                    );
                },
            )),
        };
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let bar = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let view = w.code_view(
            col,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(4.0),
            Visual {
                fill: crate::look::FIELD,
                ..Visual::NONE
            },
            def,
            line,
        );
        let dl = doc.clone();
        w.effect(move |w| {
            let light = light_background(w.theme_colour(crate::look::INK));
            let again = {
                let mut d = dl.borrow_mut();
                if d.light == light {
                    None
                } else {
                    d.light = light;
                    let lo = d.colours.keys().min().copied();
                    let hi = d.colours.keys().max().copied();
                    d.colours.clear();
                    lo.zip(hi).map(|(lo, hi)| lo as usize..hi as usize + 1)
                }
            };
            if let Some(r) = again {
                w.untrack(|w| {
                    {
                        let mut d = dl.borrow_mut();
                        d.wanted = Some(match d.wanted.take() {
                            Some(o) => o.start.min(r.start)..o.end.max(r.end),
                            None => r,
                        });
                    }
                    lex(w, &dl);
                });
            }
        });
        let find = Finder::new(w);
        find_bar(w, &doc, item, view, bar, find);
        let effect = files.as_ref().and_then(|(def, _)| effect_of(&def.doc));
        if effect.is_some() && doc.borrow().status.is_none() {
            let scope = w.rt().root();
            let s = w.within(scope, |w| w.signal(None));
            doc.borrow_mut().status = Some(s);
        }
        let status = doc.borrow().status;
        if let Some(status) = status {
            let foot = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                let Some(m) = w.get(status).filter(|m| !m.is_empty()) else {
                    return;
                };
                let t = w.label(
                    foot,
                    LayoutStyle::default().pad(4.0),
                    TextStyle {
                        face: 0,
                        size: 12.0,
                        line_height: 1.3,
                        colour: crate::look::MUTED,
                    },
                    &m,
                );
                w.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        name: Some("file status".into()),
                        live: Some(lince_content::rows::Live::Polite),
                        ..Default::default()
                    },
                );
            });
        }
        {
            let mut d = doc.borrow_mut();
            let caret = d.view(item).map(|v| v.caret).unwrap_or_default();
            d.views.retain(|v| v.item != item);
            d.views.push(View {
                item,
                node: view,
                caret,
                find: Some(find),
            });
        }
        show_marks(w, &doc, item);
        if let Some(effect) = effect {
            let dc = doc.clone();
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                if let ShellEvent::EffectChecked {
                    effect: e,
                    revision,
                    diagnostics,
                } = ev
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
        if let Some((def, docs)) = files {
            let ds = doc.clone();
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                ShellEvent::FileGranted { item: i, grants } if *i == item => {
                    if let Some(g) = grants.first() {
                        let (def, docs, grant) = (def.clone(), docs.clone(), g.clone());
                        let as_text: AsText = Rc::new(move |w: &mut World| {
                            if w.items.contains_key(&item) {
                                open_picked(w, item, &def, &docs, &grant);
                            }
                        });
                        if !taken_elsewhere(w, g, as_text.clone()) {
                            as_text(w);
                        }
                    }
                }
                ShellEvent::FileRefused { item: i, reason }
                    if *i == item && &**reason != lince_content::files::CANCELLED =>
                {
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
            if opens && mods.has(Mods::CTRL) && (ks == 0x6f || ks == 0x4f) {
                w.pick_file(
                    item,
                    lince_content::vocab::FileMode::ReadWrite,
                    lince_content::vocab::FileScope::File,
                    true,
                );
                return true;
            }
            if mods.has(Mods::CTRL)
                && (ks == keysym::LOWER_F || ks == 0x46)
                && !mods.has(Mods::SHIFT)
            {
                find.open(w, &dk, item, FindFocus::Find);
                return true;
            }
            if mods.has(Mods::CTRL) && (ks == 0x68 || ks == 0x48) {
                find.open(w, &dk, item, FindFocus::Replace);
                return true;
            }
            if mods.has(Mods::CTRL) && (ks == 0x67 || ks == 0x47) {
                find.open(w, &dk, item, FindFocus::Line);
                return true;
            }
            if ks == keysym::F3 {
                find.step(w, &dk, item, !mods.has(Mods::SHIFT));
                return true;
            }
            if mods.has(Mods::CTRL)
                && !mods.has(Mods::SHIFT)
                && (ks == keysym::LOWER_S || ks == 0x53)
                && (dk.borrow().file.is_some() || dk.borrow().key.is_some())
            {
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
                v.find = None;
            }
        });
    })
}

pub const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    pub case: bool,
    pub word: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            case: true,
            word: false,
        }
    }
}

pub fn search(rope: &Rope, needle: &str) -> Vec<usize> {
    search_with(rope, needle, SearchOptions::default())
}

pub fn search_with(rope: &Rope, needle: &str, options: SearchOptions) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let text = rope.to_string();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let whole = |b: usize, e: usize| {
        !options.word
            || (!text[..b].chars().next_back().is_some_and(is_word)
                && !text[e..].chars().next().is_some_and(is_word))
    };
    let mut out = Vec::new();
    if options.case {
        for (b, m) in text.match_indices(needle) {
            if whole(b, b + m.len()) {
                out.push(rope.byte_to_char(b));
                if out.len() >= MAX_MATCHES {
                    break;
                }
            }
        }
        return out;
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let needle: Vec<char> = needle.chars().collect();
    for (b, c) in text.char_indices() {
        if !same(c, needle[0]) {
            continue;
        }
        let mut rest = text[b..].chars();
        let mut len = 0;
        let matched = needle.iter().all(|n| {
            rest.next().is_some_and(|c| {
                len += c.len_utf8();
                same(c, *n)
            })
        });
        if matched && whole(b, b + len) {
            out.push(rope.byte_to_char(b));
            if out.len() >= MAX_MATCHES {
                break;
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindFocus {
    Find,
    Replace,
    Line,
}

#[derive(Clone, Copy)]
struct Finder {
    open: lince_content::reactive::Signal<bool>,
    found: lince_content::reactive::Signal<(Arc<str>, Arc<[usize]>)>,
    field: lince_content::reactive::Signal<NodeIdx>,
    options: lince_content::reactive::Signal<SearchOptions>,
    replacement: lince_content::reactive::Signal<NodeIdx>,
    line: lince_content::reactive::Signal<NodeIdx>,
    focus: lince_content::reactive::Signal<FindFocus>,
}

impl Finder {
    fn new(w: &mut World) -> Finder {
        Finder {
            open: w.signal(false),
            found: w.signal((Arc::from(""), Arc::from([]))),
            field: w.signal(NIL),
            options: w.signal(SearchOptions::default()),
            replacement: w.signal(NIL),
            line: w.signal(NIL),
            focus: w.signal(FindFocus::Find),
        }
    }

    fn open(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, focus: FindFocus) {
        let picked: Option<String> = {
            let d = doc.borrow();
            d.view(item)
                .and_then(|v| v.caret.selection())
                .map(|r| d.rope.slice(r).to_string())
                .filter(|t| !t.contains('\n') && !t.is_empty())
        };
        w.set(self.focus, focus);
        w.set(self.open, true);
        let field = w.peek(self.field).unwrap_or(NIL);
        if field != NIL {
            if let Some(t) = picked {
                w.set_field_text(field, &t);
            }
            let target = match focus {
                FindFocus::Find => field,
                FindFocus::Replace => w.peek(self.replacement).unwrap_or(field),
                FindFocus::Line => w.peek(self.line).unwrap_or(field),
            };
            w.set_focus(Some(target));
        } else if let Some(t) = picked {
            w.set(self.found, (Arc::from(t), Arc::from([])));
        }
    }

    fn step(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, forward: bool) {
        let (needle, matches) = w
            .peek(self.found)
            .unwrap_or_else(|| (Arc::from(""), Arc::from([])));
        if matches.is_empty() {
            return;
        }
        let Some(c) = doc.borrow().view(item).map(|v| v.caret) else {
            return;
        };
        let (start, end) = c.selection().map_or((c.at, c.at), |r| (r.start, r.end));
        let k = if forward {
            let i = matches
                .partition_point(|&m| m < end.max(start + usize::from(c.selection().is_some())));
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

    fn replace(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, with: &str) {
        let (needle, matches) = w
            .peek(self.found)
            .unwrap_or_else(|| (Arc::from(""), Arc::from([])));
        let len = needle.chars().count();
        let selected = doc
            .borrow()
            .selection(item)
            .filter(|r| r.len() == len && matches.binary_search(&r.start).is_ok());
        if let Some(r) = selected {
            let at = r.start;
            edit(w, doc, item, r, with, true);
            let delta = with.chars().count() as isize - len as isize;
            let moved: Vec<usize> = matches
                .iter()
                .filter(|m| **m != at)
                .map(|m| {
                    if *m > at {
                        (*m as isize + delta).max(0) as usize
                    } else {
                        *m
                    }
                })
                .collect();
            w.set(self.found, (needle, Arc::from(moved)));
        }
        self.step(w, doc, item, true);
    }

    fn replace_all(&self, w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, with: &str) {
        let (needle, matches) = w
            .peek(self.found)
            .unwrap_or_else(|| (Arc::from(""), Arc::from([])));
        if matches.is_empty() {
            return;
        }
        let len = needle.chars().count();
        let edits: Vec<(Range<usize>, String)> = matches
            .iter()
            .map(|m| (*m..*m + len, with.to_string()))
            .collect();
        w.set(self.found, (needle, Arc::from([])));
        apply_edits(w, doc, item, &edits);
    }
}

pub fn find(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, focus: FindFocus) {
    let finder = doc.borrow().view(item).and_then(|v| v.find);
    if let Some(f) = finder {
        f.open(w, doc, item, focus);
    }
}

fn find_bar(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    view: NodeIdx,
    bar: NodeIdx,
    find: Finder,
) {
    let doc = doc.clone();
    let ink = TextStyle {
        face: 0,
        size: 13.0,
        line_height: 1.3,
        colour: crate::look::INK,
    };
    w.effect(move |w| {
        if !w.get(find.open) {
            w.set(find.field, NIL);
            w.set(find.replacement, NIL);
            w.set(find.line, NIL);
            return;
        }
        let white = crate::look::field_visual();
        let muted = TextStyle {
            colour: crate::look::MUTED,
            ..ink
        };
        let link = TextStyle {
            colour: crate::look::ACCENT,
            ..ink
        };
        let panel = w.node(
            bar,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).pad(4.0).gap(4.0),
            Visual {
                fill: crate::look::RAISED,
                ..Visual::NONE
            },
        );
        let frame = w.node(
            panel,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0),
            Visual::NONE,
        );
        let field = w.field(
            frame,
            LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
            white,
            ink,
            FieldBinding::Local,
            false,
        );
        w.semantics(
            field,
            Semantics {
                role: Role::TextInput,
                name: Some("Find".into()),
                ..Default::default()
            },
        );
        let waiting = w
            .untrack(|w| w.peek(find.found))
            .map(|f| f.0)
            .unwrap_or_else(|| Arc::from(""));
        if !waiting.is_empty() {
            w.set_field_text(field, &waiting);
        }
        w.set(find.field, field);
        let count = w.bound_label(frame, LayoutStyle::default(), muted, move |w| {
            let (needle, m) = w.get(find.found);
            Arc::from(match (needle.is_empty(), m.len()) {
                (true, _) => String::new(),
                (false, 0) => "No matches".to_string(),
                (false, n) if n >= MAX_MATCHES => format!("{MAX_MATCHES}+ matches"),
                (false, 1) => "1 match".to_string(),
                (false, n) => format!("{n} matches"),
            })
        });
        w.semantics(
            count,
            Semantics {
                role: Role::Label,
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        for word in [false, true] {
            let b = w.bound_label(frame, LayoutStyle::default(), link, move |w| {
                let o = w.get(find.options);
                Arc::from(match (word, if word { o.word } else { o.case }) {
                    (false, true) => "Match case: on",
                    (false, false) => "Match case: off",
                    (true, true) => "Whole word: on",
                    (true, false) => "Whole word: off",
                })
            });
            w.on_click(
                b,
                Action::Fn(Rc::new(move |w: &mut World, _| {
                    let mut o = w.peek(find.options).unwrap_or_default();
                    if word {
                        o.word = !o.word;
                    } else {
                        o.case = !o.case;
                    }
                    w.set(find.options, o);
                })),
            );
            w.rows.handlers.entry(b).or_default().focusable = true;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(if word { "Whole word" } else { "Match case" }.into()),
                    ..Default::default()
                },
            );
        }
        let line = w.field(
            frame,
            LayoutStyle::default().w(Sizing::Fixed(64.0)).pad(4.0),
            white,
            ink,
            FieldBinding::Local,
            false,
        );
        w.semantics(
            line,
            Semantics {
                role: Role::TextInput,
                name: Some("Line".into()),
                ..Default::default()
            },
        );
        w.set(find.line, line);
        let second = w.node(
            panel,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0),
            Visual::NONE,
        );
        let replacement = w.field(
            second,
            LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
            white,
            ink,
            FieldBinding::Local,
            false,
        );
        w.semantics(
            replacement,
            Semantics {
                role: Role::TextInput,
                name: Some("Replace".into()),
                ..Default::default()
            },
        );
        w.set(find.replacement, replacement);
        for all in [false, true] {
            let name = if all { "Replace all" } else { "Replace" };
            let b = w.label(second, LayoutStyle::default(), link, name);
            let d = doc.clone();
            w.on_click(
                b,
                Action::Fn(Rc::new(move |w: &mut World, _| {
                    let with = w.field_text(replacement).unwrap_or("").to_string();
                    if all {
                        find.replace_all(w, &d, item, &with);
                    } else {
                        find.replace(w, &d, item, &with);
                    }
                })),
            );
            w.rows.handlers.entry(b).or_default().focusable = true;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
        }
        let focused = match w.untrack(|w| w.peek(find.focus)).unwrap_or(FindFocus::Find) {
            FindFocus::Find => field,
            FindFocus::Replace => replacement,
            FindFocus::Line => line,
        };
        w.set_focus(Some(focused));
        let job: Rc<std::cell::Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
        let d = doc.clone();
        let changed = w.untrack(|w| pulse(w, &d));
        w.effect(move |w| {
            let Some((needle, _)) = w.field_value(field) else {
                return;
            };
            let options = w.get(find.options);
            w.get(changed);
            if let Some(j) = job.take() {
                w.cancel_job(j);
            }
            let rope = d.borrow().rope.clone();
            let n2 = needle.clone();
            let j2 = job.clone();
            let id = w.job(
                move || search_with(&rope, &n2, options),
                move |w: &mut World, m: Vec<usize>| {
                    j2.set(None);
                    w.set(find.found, (needle, Arc::from(m)));
                },
            );
            job.set(Some(id));
        });
        let d1 = doc.clone();
        if let Some(f) = w.fields.get_mut(&field) {
            f.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| {
                find.step(w, &d1, item, true)
            })));
        }
        let d1 = doc.clone();
        if let Some(f) = w.fields.get_mut(&replacement) {
            f.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| {
                let with = w.field_text(replacement).unwrap_or("").to_string();
                find.replace(w, &d1, item, &with);
            })));
        }
        let d1 = doc.clone();
        if let Some(f) = w.fields.get_mut(&line) {
            f.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| {
                if let Some(n) = w
                    .field_text(line)
                    .and_then(|t| t.trim().parse::<usize>().ok())
                    .filter(|n| *n > 0)
                {
                    go_to_line(w, &d1, item, n - 1);
                    w.set_focus(Some(view));
                }
            })));
        }
        for f in [field, replacement, line] {
            let d2 = doc.clone();
            let h = w.rows.handlers.entry(f).or_default();
            h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
                use lince_content::vocab::Mods;
                match ks {
                    keysym::ESCAPE => {
                        w.set(find.open, false);
                        w.set_focus(Some(view));
                        true
                    }
                    keysym::RETURN if mods.has(Mods::SHIFT) && f == field => {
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
        }
    });
}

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

fn lex(w: &mut World, doc: &Rc<RefCell<Doc>>) {
    let (rope, edits, wanted, lexer, revision, light) = {
        let mut d = doc.borrow_mut();
        if d.lexing || d.syntax == Syntax::Plain || (d.edits.is_empty() && d.wanted.is_none()) {
            return;
        }
        let Some(wanted) = d.wanted.take().or_else(|| d.views.first().map(|_| 0..0)) else {
            return;
        };
        d.lexing = true;
        (
            d.rope.clone(),
            std::mem::take(&mut d.edits),
            wanted,
            d.lexer.clone(),
            d.revision,
            d.light,
        )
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
            lx.light = light;
            lx.spans(&rope, wanted)
        },
        move |w: &mut World, spans: Vec<(u32, Option<Spans>)>| {
            let (views, count) = {
                let mut d = doc.borrow_mut();
                d.lexing = false;
                let stale = d.revision != revision || d.light != light;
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
                let views: Vec<NodeIdx> = d
                    .views
                    .iter()
                    .map(|v| v.node)
                    .filter(|n| *n != NIL)
                    .collect();
                (
                    views
                        .into_iter()
                        .map(|v| (v, changed.clone()))
                        .collect::<Vec<_>>(),
                    d.rope.len_lines() as u32,
                )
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

fn follow_body(w: &mut World, doc: &Rc<RefCell<Doc>>, text: &str) {
    let range;
    let replacement;
    {
        let d = doc.borrow();
        if d.rope == text {
            return;
        }
        let (at, deleted, inserted) = lince_content::text::session::diff(&d.text(), text);
        range = d.rope.byte_to_char(at)..d.rope.byte_to_char(at + deleted);
        replacement = inserted;
    }
    edit(w, doc, ItemId::MAX, range, replacement, false);
}

fn edit(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    range: Range<usize>,
    text: &str,
    record: bool,
) {
    let (first, removed, inserted, count, views) = {
        let mut d = doc.borrow_mut();
        let len = d.rope.len_chars();
        let range = range.start.min(len)..range.end.min(len);
        if let Some((uid, field)) = d.body
            && record
        {
            let current = w.store.peek(uid, field).display();
            if d.rope != &*current {
                drop(d);
                follow_body(w, doc, &current);
                return;
            }
            let at = d.rope.char_to_byte(range.start);
            let delete = d.rope.char_to_byte(range.end) - at;
            if len - range.len() + text.chars().count() > 65_536
                || !w.edit_text(uid, field, at, delete, text)
            {
                return;
            }
        }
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
        if d.body.is_some() {
            d.saved = d.rope.clone();
            if d.syntax != Syntax::Lingua {
                d.findings.clear();
            }
        } else if record {
            d.redo.clear();
            let joined = match d.undo.last_mut() {
                Some(s)
                    if removed.is_empty()
                        && !text.contains('\n')
                        && s.removed.is_empty()
                        && !s.inserted.contains('\n')
                        && s.at + s.inserted.chars().count() == range.start =>
                {
                    s.inserted.push_str(text);
                    s.caret_after = caret_after;
                    true
                }
                _ => false,
            };
            if !joined {
                d.undo.push(Step {
                    at: range.start,
                    removed: removed.clone(),
                    inserted: text.to_string(),
                    caret_before,
                    caret_after,
                });
                if d.undo.len() > MAX_UNDO {
                    d.undo.remove(0);
                }
            }
        }
        let delta = inserted_chars as isize - (range.end - range.start) as isize;
        for v in d.views.iter_mut() {
            if v.item == item {
                v.caret = Caret {
                    at: caret_after,
                    anchor: None,
                    goal: None,
                };
            } else if v.caret.at >= range.end {
                v.caret.at = (v.caret.at as isize + delta).max(0) as usize;
                v.caret.anchor = None;
            } else if v.caret.at > range.start {
                v.caret.at = range.start;
                v.caret.anchor = None;
            }
        }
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
        let views: Vec<(ItemId, NodeIdx)> = d
            .views
            .iter()
            .filter(|v| v.node != NIL)
            .map(|v| (v.item, v.node))
            .collect();
        (
            first as u32,
            removed_lines as u32,
            inserted_lines as u32,
            d.rope.len_lines() as u32,
            views,
        )
    };
    if doc.borrow().syntax == Syntax::Lingua && !doc.borrow().marks().is_empty() {
        mark_lines(w, doc, Vec::new());
    }
    for (it, v) in views {
        w.code_edit(v, first, removed, inserted, count);
        show_marks(w, doc, it);
    }
    reveal(w, doc, item);
    lex(w, doc);
    beat(w, doc);
}

pub fn replace(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    range: Range<usize>,
    text: &str,
) {
    edit(w, doc, item, range, text, true);
}

pub fn apply_edits(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    edits: &[(Range<usize>, String)],
) {
    let mut sorted: Vec<&(Range<usize>, String)> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.0.start, e.0.end));
    let (Some(first), Some(last)) = (sorted.first(), sorted.last()) else {
        return;
    };
    let (span, text) = {
        let d = doc.borrow();
        let len = d.rope.len_chars();
        let span = first.0.start.min(len)..last.0.end.min(len);
        let mut text = String::new();
        let mut at = span.start;
        for (r, t) in sorted.iter().map(|e| (&e.0, &e.1)) {
            let (a, b) = (r.start.min(len), r.end.min(len));
            if a < at || b < a {
                continue;
            }
            text.extend(d.rope.slice(at..a).chunks());
            text.push_str(t);
            at = b;
        }
        text.extend(d.rope.slice(at..span.end.max(at)).chunks());
        (span, text)
    };
    edit(w, doc, item, span, &text, true);
}

pub fn select(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, range: Range<usize>) {
    set_caret(w, doc, item, range.start, false, None);
    if range.end != range.start {
        set_caret(w, doc, item, range.end, true, None);
    }
}

pub fn go_to_line(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, line: usize) {
    let at = {
        let d = doc.borrow();
        d.rope
            .line_to_char(line.min(d.rope.len_lines().saturating_sub(1)))
    };
    set_caret(w, doc, item, at, false, None);
}

pub fn mark_lines(w: &mut World, doc: &Rc<RefCell<Doc>>, marks: Vec<(u32, Arc<str>)>) {
    let (views, count, lines) = {
        let mut d = doc.borrow_mut();
        let old: Vec<u32> = d.findings.iter().map(|f| f.0).collect();
        d.findings = marks;
        let mut lines: Vec<u32> = old
            .into_iter()
            .chain(d.findings.iter().map(|f| f.0))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        let count = d.rope.len_lines() as u32;
        lines.retain(|l| *l < count);
        let views: Vec<NodeIdx> = d
            .views
            .iter()
            .map(|v| v.node)
            .filter(|n| *n != NIL)
            .collect();
        (views, count, lines)
    };
    for v in views {
        for r in runs(&lines) {
            w.code_edit(v, r.start, r.len() as u32, r.len() as u32, count);
        }
    }
}

pub fn indent(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, outdent: bool) {
    let (edits, first, last) = {
        let d = doc.borrow();
        let Some(c) = d.view(item).map(|v| v.caret) else {
            return;
        };
        let r = c.selection().unwrap_or(c.at..c.at);
        let first = d.rope.char_to_line(r.start);
        let mut last = d.rope.char_to_line(r.end);
        if last > first && d.rope.line_to_char(last) == r.end {
            last -= 1;
        }
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for l in first..=last {
            let start = d.rope.line_to_char(l);
            let text = line_text(&d.rope, l);
            if outdent {
                let n = if text.starts_with('\t') {
                    1
                } else {
                    text.chars()
                        .take(usize::from(d.tab))
                        .take_while(|c| *c == ' ')
                        .count()
                };
                if n > 0 {
                    edits.push((start..start + n, String::new()));
                }
            } else if !text.is_empty() {
                edits.push((start..start, "\t".to_string()));
            }
        }
        (edits, first, last)
    };
    if edits.is_empty() {
        return;
    }
    apply_edits(w, doc, item, &edits);
    let (a, b) = {
        let d = doc.borrow();
        (d.rope.line_to_char(first), d.line_end(last))
    };
    select(w, doc, item, a..b);
}

fn mark_findings(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    found: &[lince_content::vocab::EffectDiagnostic],
) {
    let marks: Vec<(u32, Arc<str>)> = found
        .iter()
        .filter_map(|f| {
            f.line
                .map(|l| (l.saturating_sub(1), Arc::from(&*f.message)))
        })
        .collect();
    let said: Option<Arc<str>> = found.first().map(|f| {
        let at = match (f.line, f.column) {
            (Some(l), Some(c)) => format!("Line {l}, column {c}: "),
            (Some(l), None) => format!("Line {l}: "),
            _ => String::new(),
        };
        let more = if found.len() > 1 {
            format!(" ({} more)", found.len() - 1)
        } else {
            String::new()
        };
        Arc::from(format!("{at}{}{more}", f.message))
    });
    mark_lines(w, doc, marks);
    let status = doc.borrow().status;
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
        (
            v.node,
            CodeMarks {
                caret: Some(caret),
                anchor: v.caret.anchor.map(|a| d.line_col(a)),
            },
        )
    };
    w.code_set_marks(marks.0, marks.1);
}

pub const COL_MARGIN: u32 = 4;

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

fn set_caret(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    at: usize,
    extend: bool,
    goal: Option<u32>,
) {
    {
        let mut d = doc.borrow_mut();
        let len = d.rope.len_chars();
        let Some(v) = d.view_mut(item) else {
            return;
        };
        let anchor = if extend {
            v.caret.anchor.or(Some(v.caret.at))
        } else {
            None
        };
        v.caret = Caret {
            at: at.min(len),
            anchor,
            goal,
        };
    }
    show_marks(w, doc, item);
    reveal(w, doc, item);
}

fn press(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    line: u32,
    col: u32,
    clicks: u8,
    shift: bool,
) {
    let at = doc.borrow().char_at(line, col);
    if clicks >= 2 {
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

fn insert(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, text: &str) {
    let Some(c) = doc.borrow().view(item).map(|v| v.caret) else {
        return;
    };
    let range = c.selection().unwrap_or(c.at..c.at);
    let text = text.replace("\r\n", "\n");
    edit(w, doc, item, range, &text, true);
}

pub fn undo(w: &mut World, doc: &Rc<RefCell<Doc>>, item: ItemId, redo: bool) {
    let body = doc.borrow().body;
    if let Some((uid, field)) = body {
        let session = w.session(uid, field);
        let change = if redo {
            session.redo_edit()
        } else {
            session.undo_edit()
        };
        if let Some((at, delete, text)) = change {
            w.edit_text_from_history(uid, field, at, delete, &text);
            let current = w.store.peek(uid, field).display();
            follow_body(w, doc, &current);
            let caret = doc
                .borrow()
                .rope
                .byte_to_char((at + text.len()).min(current.len()));
            set_caret(w, doc, item, caret, false, None);
        }
        return;
    }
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

fn key(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    ks: u32,
    mods: lince_content::vocab::Mods,
) -> bool {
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
        let vh = if node == NIL {
            600.0
        } else {
            w.rows.lbox[node as usize].h
        };
        ((vh / h) as u32).saturating_sub(1).max(1)
    };
    match ks {
        keysym::LEFT if !shift && c.selection().is_some() => set_caret(
            w,
            doc,
            item,
            c.selection().map_or(c.at, |r| r.start),
            false,
            None,
        ),
        keysym::RIGHT if !shift && c.selection().is_some() => set_caret(
            w,
            doc,
            item,
            c.selection().map_or(c.at, |r| r.end),
            false,
            None,
        ),
        keysym::LEFT => {
            let at = if ctrl {
                word_left(&doc.borrow().rope, c.at)
            } else {
                c.at.saturating_sub(1)
            };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::RIGHT => {
            let at = if ctrl {
                word_right(&doc.borrow().rope, c.at)
            } else {
                c.at + 1
            };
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
                let d = doc.borrow();
                let start = d.rope.line_to_char(line as usize);
                let text = line_text(&d.rope, line as usize);
                let indent = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                if c.at == start + indent {
                    start
                } else {
                    start + indent
                }
            };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::END => {
            let at = if ctrl {
                doc.borrow().rope.len_chars()
            } else {
                doc.borrow().line_end(line as usize)
            };
            set_caret(w, doc, item, at, shift, None);
        }
        keysym::BACKSPACE => {
            let range = c.selection().unwrap_or(if ctrl {
                word_left(&doc.borrow().rope, c.at)..c.at
            } else {
                c.at.saturating_sub(1)..c.at
            });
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
            let indent: String = line_text(&doc.borrow().rope, line as usize)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            insert(w, doc, item, &format!("\n{indent}"));
        }
        keysym::TAB | ISO_LEFT_TAB if !ctrl => {
            let lines = c.selection().is_some_and(|r| {
                let d = doc.borrow();
                d.rope.char_to_line(r.start) != d.rope.char_to_line(r.end)
            });
            if shift || ks == ISO_LEFT_TAB {
                indent(w, doc, item, true);
            } else if lines {
                indent(w, doc, item, false);
            } else {
                insert(w, doc, item, "\t");
            }
        }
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

const ISO_LEFT_TAB: u32 = 0xfe20;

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

    #[test]
    fn undo_to_saved_contents_preserves_a_disk_conflict() {
        let doc = Doc::new("café", Syntax::Plain, 4);
        let mut d = doc.borrow_mut();
        d.conflict = true;
        d.rope.insert(4, "!");
        assert!(d.dirty());
        d.rope.remove(4..5);
        d.revision += 2;
        assert!(!d.dirty());
        assert!(d.conflict());
    }

    #[test]
    fn moving_a_folder_retargets_shared_files_only_within_that_folder() {
        let docs = DocStore::default();
        for path in ["root/a/file", "root/ab/file"] {
            let d = Doc::new("", Syntax::Plain, 4);
            d.borrow_mut().file = Some(path.into());
            docs.docs.borrow_mut().insert(path.into(), d);
        }
        let old = docs.doc("root/a/file").unwrap();
        docs.relocate("root/a", "root/b");
        assert!(Rc::ptr_eq(&old, &docs.doc("root/b/file").unwrap()));
        assert_eq!(old.borrow().file.as_deref(), Some("root/b/file"));
        assert!(docs.doc("root/ab/file").is_some());
    }

    fn tokens(line: &str, state: LineState) -> (Vec<(Range<usize>, Token)>, LineState) {
        let mut out = Vec::new();
        let s = lex_line(Syntax::Rust, line, state, &mut out);
        (out, s)
    }

    #[test]
    fn the_lexer_finds_the_four_classes_and_carries_comments_and_strings_over_lines() {
        let (t, s) = tokens("fn main() { let x = 42; // done", LineState::Code);
        assert_eq!(s, LineState::Code);
        assert_eq!(
            t,
            vec![
                (0..2, Token::Keyword),
                (12..15, Token::Keyword),
                (20..22, Token::Number),
                (24..31, Token::Comment)
            ]
        );
        let (t, s) = tokens("let s = \"open /* not a comment", LineState::Code);
        assert_eq!(s, LineState::Str);
        assert_eq!(t.last().unwrap().1, Token::Str);
        let (t, s) = tokens("still\" ; /* a /* nested */ comment", LineState::Str);
        assert_eq!(s, LineState::Comment(1));
        assert_eq!(t[0], (0..6, Token::Str));
        let (_, s) = tokens("ends */ fn", LineState::Comment(1));
        assert_eq!(s, LineState::Code);
        let (t, _) = tokens("fn f<'a>(c: char) { 'x' }", LineState::Code);
        assert!(
            t.iter().any(|(r, k)| *k == Token::Str && *r == (20..23)),
            "{t:?}"
        );
        assert!(
            !t.iter().any(|(r, k)| *k == Token::Str && r.start == 5),
            "{t:?}"
        );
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
        let at = rope.line_to_char(10) + 4;
        rope.insert(at, "x");
        lx.edit(&rope, 10, 1, 1);
        assert!(
            lx.lexed - lexed <= 2,
            "{} lines lexed for one keystroke",
            lx.lexed - lexed
        );
        let at = rope.line_to_char(10);
        rope.insert(at, "/*");
        let lexed = lx.lexed;
        lx.edit(&rope, 10, 1, 1);
        assert!(lx.lexed - lexed >= 980);
        let s = lx.spans(&rope, 500..501);
        assert_eq!(
            s[0].1.as_ref().map(|v| v[0].1),
            Some(Token::Comment.colour(false))
        );
    }

    #[test]
    fn the_other_languages_colour_their_comments_strings_and_keywords() {
        assert_eq!(Syntax::for_name("flake.nix"), Syntax::Hash);
        assert_eq!(Syntax::for_name("main.ts"), Syntax::C);
        assert_eq!(Syntax::for_name("lib.rs"), Syntax::Rust);
        assert_eq!(Syntax::for_name("notes.txt"), Syntax::Plain);
        let mut out = Vec::new();
        let s = lex_line(
            Syntax::Hash,
            "let u = 'https://x' # note",
            LineState::Code,
            &mut out,
        );
        assert_eq!(s, LineState::Code);
        assert_eq!(
            out,
            vec![
                (0..3, Token::Keyword),
                (8..19, Token::Str),
                (20..26, Token::Comment)
            ]
        );
        let s = lex_line(
            Syntax::C,
            "const s = `open // not a comment",
            LineState::Code,
            &mut out,
        );
        assert_eq!(s, LineState::Code);
        assert_eq!(out, vec![(0..5, Token::Keyword), (10..32, Token::Str)]);
        let s = lex_line(Syntax::C, "return 1; /* open", LineState::Code, &mut out);
        assert_eq!(s, LineState::Comment(1));
    }

    #[test]
    fn a_search_follows_case_and_whole_words() {
        let rope = Rope::from_str("Cat cat catalogue\nCAT concat éCat");
        assert_eq!(search(&rope, "cat"), vec![4, 8, 25]);
        let any = SearchOptions {
            case: false,
            word: false,
        };
        assert_eq!(search_with(&rope, "cat", any), vec![0, 4, 8, 18, 25, 30]);
        let words = SearchOptions {
            case: false,
            word: true,
        };
        assert_eq!(search_with(&rope, "cat", words), vec![0, 4, 18]);
        assert_eq!(
            search_with(
                &rope,
                "CAT",
                SearchOptions {
                    case: true,
                    word: true
                }
            ),
            vec![18]
        );
        assert!(search_with(&rope, "", any).is_empty());
    }
}
