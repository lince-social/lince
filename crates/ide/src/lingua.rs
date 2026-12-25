use crate::lang::{Offer, Suggestions};
use crate::runs::{
    Completion, IdeRun, LinguaMatch, LinguaReport, MAX_TOOL_BYTES, TextEdit, lingua_token,
};
use lince_components::editor::{self, Doc, LineState, Syntax, Token};
use lince_content::code::CodeTools;
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::runs::RunState;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

fn spans(line: &str) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    editor::lex_line(Syntax::Lingua, line, LineState::Code, &mut spans);
    spans
}

fn link(line: &str, byte: Option<usize>) -> Option<&str> {
    if !line.contains('@') {
        return None;
    }
    spans(line).into_iter().find_map(|(range, kind)| {
        let text = &line[range.clone()];
        (kind == Token::Keyword
            && text.starts_with('@')
            && lingua_token(text, false)
            && byte.is_none_or(|b| range.contains(&b)))
        .then_some(text)
    })
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn context(doc: &Doc, at: usize) -> Option<(Range<usize>, String)> {
    let line = doc.rope.char_to_line(at);
    let start = doc.rope.line_to_char(line);
    let byte = doc.rope.line(line).char_to_byte(at - start);
    let line = editor::line_text(&doc.rope, line);
    let byte = byte.min(line.len());
    for (range, kind) in spans(&line) {
        if range.start < byte && byte <= range.end {
            let token = &line[range.clone()];
            if kind == Token::Keyword && token.starts_with(['@', '#']) {
                let prefix = &line[range.start..byte];
                let first = at - prefix.chars().count();
                return lingua_token(prefix, true)
                    .then(|| (first..first + token.chars().count(), prefix.into()));
            }
            if matches!(kind, Token::Comment | Token::Str | Token::Number) {
                return None;
            }
        }
    }
    let mut first = byte;
    let mut end = byte;
    while first > 0 && is_word(line.as_bytes()[first - 1]) {
        first -= 1;
    }
    while end < line.len() && is_word(line.as_bytes()[end]) {
        end += 1;
    }
    Some((
        at - (byte - first)..at + (end - byte),
        line[first..byte].to_owned(),
    ))
}

fn locals(source: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut scopes = Vec::new();
    let mut binding = None;
    let mut pending = None;
    let mut loop_var = None;
    let mut depth: usize = 0;
    let mut tokens = Vec::new();
    for line in source.split_inclusive('\n') {
        editor::lex_line(Syntax::Lingua, line, LineState::Code, &mut tokens);
        let mut skip = tokens
            .iter()
            .filter(|(range, kind)| {
                *kind != Token::Keyword || line[range.clone()].starts_with(['@', '#'])
            })
            .peekable();
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if let Some((range, _)) = skip.peek()
                && range.start == i
            {
                i = range.end;
                skip.next();
                continue;
            }
            let start = i;
            i += 1;
            match bytes[start] {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b'{' => {
                    scopes.push(names.len());
                    if depth == 0
                        && let Some(name) = loop_var.take()
                    {
                        names.push(name);
                    }
                }
                b'}' => {
                    names.truncate(scopes.pop().unwrap_or(0));
                    if pending.is_some_and(|(_, scope)| scope > scopes.len()) {
                        pending = None;
                    }
                }
                b';' => {
                    if let Some((name, _)) = pending.take() {
                        names.push(name);
                    }
                    binding = None;
                    loop_var = None;
                }
                c if c.is_ascii_alphabetic() || c == b'_' => {
                    while i < bytes.len() && is_word(bytes[i]) {
                        i += 1;
                    }
                    let word = &line[start..i];
                    match binding.take() {
                        Some("let") => pending = Some((word, scopes.len())),
                        Some("for") => loop_var = Some(word),
                        _ if matches!(word, "let" | "for") => binding = Some(word),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if depth == 0
            && line.ends_with('\n')
            && !line.trim_end().ends_with('=')
            && let Some((name, scope)) = pending
            && scope == scopes.len()
        {
            names.push(name);
            pending = None;
        }
    }
    names
}

fn words(source: &str, prefix: &str, range: Range<usize>) -> Vec<Completion> {
    let names = locals(source);
    let mut items: Vec<Completion> = Vec::new();
    for word in names
        .into_iter()
        .rev()
        .chain(editor::LINGUA_WORDS.iter().copied())
    {
        if word.starts_with(prefix) && word != prefix && !items.iter().any(|c| &*c.label == word) {
            items.push(Completion {
                label: word.into(),
                edits: vec![TextEdit {
                    range: range.clone(),
                    text: word.into(),
                }],
            });
            if items.len() == 10 {
                break;
            }
        }
    }
    items
}

#[derive(Clone)]
pub(crate) struct Assist {
    pub doc: Rc<RefCell<Doc>>,
    pub item: ItemId,
    pub file: Option<Arc<str>>,
    pub suggestions: Rc<Suggestions>,
    pub message: Signal<Arc<str>>,
}

impl Assist {
    fn current(&self, w: &World, view: NodeIdx, revision: u64) -> bool {
        let d = self.doc.borrow();
        w.rt_ref().signal_alive(self.suggestions.offer.id)
            && d.view_node(self.item) == Some(view)
            && d.revision == revision
    }

    fn present(&self, w: &mut World, revision: u64, items: Vec<Completion>, manual: bool) {
        if manual {
            w.set(
                self.message,
                if items.is_empty() {
                    "No matching names".into()
                } else {
                    "".into()
                },
            );
        }
        let offer = (!items.is_empty()).then(|| {
            Rc::new(Offer {
                caret: self.doc.borrow().caret(self.item),
                file: self.file.clone().unwrap_or_default(),
                revision,
                items,
            })
        });
        w.set(self.suggestions.offer, offer);
    }

    pub fn complete(&self, w: &mut World, manual: bool) {
        self.suggestions.dismiss(w);
        let d = self.doc.borrow();
        let Some(view) = d.view_node(self.item) else {
            return;
        };
        let Some(caret) = d.caret(self.item) else {
            return;
        };
        let at = caret.at.min(d.rope.len_chars());
        let revision = d.revision;
        if d.rope.len_bytes() > MAX_TOOL_BYTES {
            if manual {
                w.set(
                    self.message,
                    "Script exceeds the language tool limit".into(),
                );
            }
            return;
        }
        let Some((range, prefix)) = context(&d, at) else {
            return self.present(w, revision, Vec::new(), manual);
        };
        if !prefix.starts_with(['@', '#']) {
            if !manual && prefix.len() < 2 {
                return;
            }
            let items = words(&d.rope.slice(..range.start).to_string(), &prefix, range);
            return self.present(w, revision, items, manual);
        }
        let token: Arc<str> = prefix.into();
        let run = IdeRun::LinguaLookup {
            token: token.clone(),
            open: false,
        };
        let id = w.run(Some(self.item), None, &run.spec());
        self.suggestions.lookup.set(Some(id));
        let this = self.clone();
        w.on_run_end(id, move |w, state| {
            if this.suggestions.lookup.get() != Some(id) {
                w.forget_run(id);
                return;
            }
            this.suggestions.lookup.set(None);
            if this.current(w, view, revision) && this.doc.borrow().caret(this.item) == Some(caret)
            {
                if let Some(rows) = state.reply().and_then(|r| r.get::<Vec<LinguaMatch>>()) {
                    let items = rows
                        .iter()
                        .filter(|m| m.token != token || range.end > at)
                        .map(|m| Completion {
                            label: m.label.clone(),
                            edits: vec![TextEdit {
                                range: range.clone(),
                                text: m.token.clone(),
                            }],
                        })
                        .collect();
                    this.present(w, revision, items, manual);
                } else if let RunState::Failed(why) = state {
                    w.set(this.message, why.clone());
                }
            }
            w.forget_run(id);
        });
    }

    fn follow(&self, w: &mut World, view: NodeIdx, line: u32, col: u32) -> bool {
        let d = self.doc.borrow();
        let at = d.char_at(line, col);
        let i = line as usize;
        if i >= d.rope.len_lines() {
            return false;
        }
        let text = editor::line_text(&d.rope, i);
        let byte = d.rope.char_to_byte(at) - d.rope.line_to_byte(i);
        let Some(token) = link(&text, Some(byte)) else {
            return false;
        };
        let run = IdeRun::LinguaLookup {
            token: token.into(),
            open: true,
        };
        let revision = d.revision;
        let id = w.run(Some(self.item), None, &run.spec());
        let this = self.clone();
        w.on_run_end(id, move |w, state| {
            if this.current(w, view, revision) {
                if let Some(uid) = state.reply().and_then(|r| r.get::<Arc<str>>()) {
                    let root = w.rt().root();
                    let event = w.rt().event_name("open-record-uid");
                    w.emit(root, event, Rc::new(uid.clone()));
                } else if let RunState::Failed(why) = state {
                    w.set(this.message, why.clone());
                }
            }
            w.forget_run(id);
        });
        true
    }

    pub fn attach(&self, w: &mut World, enabled: impl Fn(&mut World) -> bool + 'static) {
        let Some(view) = self.doc.borrow().view_node(self.item) else {
            return;
        };
        let doc = self.doc.clone();
        let this = self.clone();
        w.code_tools(
            view,
            CodeTools {
                hint: Rc::new(move |line| {
                    let d = doc.borrow();
                    if let Some((_, reason)) = d.marks().iter().find(|(n, _)| *n == line) {
                        return Some(reason.clone());
                    }
                    let i = line as usize;
                    if i >= d.rope.len_lines() {
                        return None;
                    }
                    let text = editor::line_text(&d.rope, i);
                    link(&text, None).map(|_| "Ctrl+click an @reference to open its Record".into())
                }),
                follow: Rc::new(move |w, line, col| this.follow(w, view, line, col)),
            },
        );
        let pulse = editor::pulse(w, &self.doc);
        let this = self.clone();
        let previous = Cell::new(None);
        w.effect(move |w| {
            w.get(pulse);
            if !enabled(w) {
                return;
            }
            let d = this.doc.borrow();
            if d.loading() || d.rope.len_bytes() > MAX_TOOL_BYTES {
                return;
            }
            let revision = d.revision;
            let changed = previous
                .replace(Some(revision))
                .is_some_and(|old| old != revision);
            let caret = d.caret(this.item);
            drop(d);
            this.suggestions.automatic.set(changed);
            let running = Rc::new(Cell::new(None));
            let request = running.clone();
            let suggestions = this.suggestions.clone();
            let this = this.clone();
            let timer = w.after(320_000_000, move |w| {
                if !this.current(w, view, revision) {
                    return;
                }
                if this.suggestions.automatic.take()
                    && w.focus == Some((this.item, view))
                    && this.doc.borrow().caret(this.item) == caret
                    && this.doc.borrow().selection(this.item).is_none()
                {
                    this.complete(w, false);
                }
                let run = IdeRun::Lingua {
                    text: this.doc.borrow().text().into(),
                    format: false,
                    file: this.file.is_some(),
                };
                let id = w.run(Some(this.item), None, &run.spec());
                request.set(Some(id));
                w.on_run_end(id, move |w, state| {
                    request.set(None);
                    if this.current(w, view, revision)
                        && let Some(report) = state.reply().and_then(|r| r.get::<LinguaReport>())
                    {
                        let last = this.doc.borrow().rope.len_lines().saturating_sub(1) as u32;
                        let marks = report
                            .issue
                            .iter()
                            .map(|(line, why)| ((*line).min(last), why.clone()))
                            .collect();
                        editor::mark_lines(w, &this.doc, marks);
                    }
                    w.forget_run(id);
                });
            });
            w.on_cleanup(move |w| {
                w.cancel_timer(timer);
                suggestions.dismiss(w);
                if let Some(id) = running.take() {
                    w.forget_run(id);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_visible_bindings_and_builtins_outside_comments_and_strings() {
        let source = r#"
            let total = 4; // let fake = 1;
            print("let string = 2; {");
            if true { let private = 0; }
            for item in [{value: 10}] {
                let amount = get(item, "value");
                let current = "#;
        assert_eq!(locals(source), ["total", "item", "amount"]);
        assert_eq!(
            locals("let pears = 42\nif true { let hidden = 1 }\nprint("),
            ["pears"]
        );
        assert_eq!(locals(&format!("{source} 0; }}")), ["total"]);
        assert_eq!(&*words(source, "am", 1..3)[0].label, "amount");
        assert_eq!(&*words(source, "pri", 1..4)[0].label, "print");
        assert!(words(source, "fak", 1..4).is_empty());
        let doc = Doc::new("print(\"@book\"); // @book", Syntax::Lingua, 4);
        assert!(context(&doc.borrow(), 11).is_none());
        assert!(context(&doc.borrow(), 24).is_none());
    }

    #[test]
    fn follows_only_real_references_and_replaces_a_whole_token_in_character_coordinates() {
        let code = "print(\"á🍏\", @one/two.v3, #tópos); // @three";
        let point = code.find("two").unwrap();
        assert_eq!(link(code, Some(point)), Some("@one/two.v3"));
        assert_eq!(link(code, Some(code.find("three").unwrap())), None);
        assert_eq!(link(r#"print("@abc");"#, None), None);
        assert_eq!(link(code, Some(code.find("#tópos").unwrap())), None);
        let doc = Doc::new(code, Syntax::Lingua, 2);
        let d = doc.borrow();
        let (range, prefix) = context(&d, code[..point].chars().count()).unwrap();
        assert_eq!(prefix, "@one/");
        assert_eq!(d.rope.slice(range).to_string(), "@one/two.v3");
        let point = code.find("pos").unwrap();
        let (range, prefix) = context(&d, code[..point].chars().count()).unwrap();
        assert_eq!(prefix, "#tó");
        assert_eq!(d.rope.slice(range).to_string(), "#tópos");
        for invalid in ["@", "@bad id", "@bad\n", "@.dot", "no-at", "#concept"] {
            let run = IdeRun::LinguaLookup {
                token: invalid.into(),
                open: true,
            };
            assert!(IdeRun::parse(&run.spec()).unwrap().is_err());
        }
    }
}
