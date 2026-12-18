//! The language tools: installed programs the user names per language — a language server
//! (diagnostics, completion, formatting), a formatter and a linter fed through standard input.
//! Connecting is the user's act and downloads nothing; the programs run in the Program's adapter
//! ([`crate::runs`]), never on the interaction threads.
//!
//! A server is shared by the files of one language in one granted folder, at most four at once
//! per IDE. Whatever a tool answers is applied only if the text is still the one it was asked
//! about; an answer for an older text says so and is dropped.

use crate::runs::{
    Completion, Completions, Diagnostic, Edits, IdeRun, MAX_ARG_BYTES, MAX_ARGS, MAX_TOOL_BYTES,
    Mailbox, ServerEvent, TextEdit, ToolOutput, place,
};
use crate::state::{self, Kept};
use crate::{LangTools, language_of};
use lince_components::editor::{self, Doc};
use lince_content::bus::MutationId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{TimerId, World};
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// Language servers connected at once per IDE.
pub(crate) const MAX_SERVERS: usize = 4;
/// A connected server hears of an edit this long after the last one.
const SYNC_AFTER_NS: u64 = 400_000_000;
/// Completions and diagnostics listed at once.
const MAX_OFFERED: usize = 12;
const MAX_LISTED: usize = 50;

/// A language server this IDE connected.
struct Session {
    run: MutationId,
    ready: bool,
    formatting: bool,
}

/// What a server offered to complete, and the text it was asked about.
pub(crate) struct Offer {
    pub file: Arc<str>,
    pub revision: u64,
    pub items: Vec<Completion>,
}

/// The language tools' state apart from the rows.
pub(crate) struct State {
    sessions: RefCell<FxHashMap<Arc<str>, Session>>,
    /// Bumped when a session or what a server found changes.
    pub rev: Signal<u64>,
    diagnostics: RefCell<FxHashMap<Arc<str>, Rc<Vec<Diagnostic>>>>,
    pub offer: Signal<Option<Rc<Offer>>>,
    pub message: Signal<Arc<str>>,
    /// What the linter wrote.
    pub output: Signal<Arc<str>>,
    /// The request under way (a completion, a formatting, a command).
    busy: Cell<Option<MutationId>>,
    sync_timer: Cell<Option<TimerId>>,
    synced: Cell<Option<MutationId>>,
    /// The panel's three command fields while it is built.
    fields: Cell<[NodeIdx; 3]>,
}

impl PartialEq for Offer {
    fn eq(&self, o: &Offer) -> bool {
        self.file == o.file && self.revision == o.revision && self.items == o.items
    }
}

impl State {
    pub(crate) fn new(w: &mut World) -> State {
        State {
            sessions: RefCell::default(),
            rev: w.signal(0),
            diagnostics: RefCell::default(),
            offer: w.signal(None),
            message: w.signal(Arc::from("")),
            output: w.signal(Arc::from("")),
            busy: Cell::new(None),
            sync_timer: Cell::new(None),
            synced: Cell::new(None),
            fields: Cell::new([NIL; 3]),
        }
    }

    /// The item is closed: its timers go (its runs go with the item).
    pub(crate) fn release(&self, w: &mut World) {
        if let Some(id) = self.sync_timer.take() {
            w.cancel_timer(id);
        }
    }
}

/// The active file as the language tools see it.
struct Target {
    file: Arc<str>,
    language: &'static str,
    doc: Rc<RefCell<Doc>>,
    /// The server it shares: its language and its grant.
    key: Arc<str>,
}

fn key_of(language: &str, file: &str) -> Arc<str> {
    Arc::from(format!("{language}\n{}", place::root_of(file)))
}

/// The server a file in a tab shares, when its name says a language.
fn key_for(w: &World, k: &Kept, file: &str) -> Option<Arc<str>> {
    let tab = w
        .peek(k.tabs)?
        .iter()
        .find(|t| &*t.source == file)
        .cloned()?;
    language_of(&tab.name).map(|l| key_of(l, file))
}

fn target(w: &World, k: &Kept) -> Result<Target, String> {
    let (tab, doc) = k.current(w).ok_or("Open a file first")?;
    // A project member lives in its project's session, not in a folder a tool could read.
    if editor::is_project_member(&tab.source) {
        return Err(
            "Language tools read files on disk; a project member is edited in its project".into(),
        );
    }
    let language = language_of(&tab.name).ok_or("Choose a file with a supported language")?;
    Ok(Target {
        key: key_of(language, &tab.source),
        file: tab.source,
        language,
        doc,
    })
}

/// The text of the target, when the tools take it.
fn text_of(t: &Target) -> Result<(Arc<str>, u64), String> {
    let d = t.doc.borrow();
    if d.rope.len_bytes() > MAX_TOOL_BYTES {
        return Err("Language tools are limited to files up to 2 MiB".into());
    }
    Ok((Arc::from(d.rope.to_string()), d.revision))
}

fn message(w: &mut World, k: &Kept, text: &str) {
    w.set(k.lang.message, Arc::from(text));
    state::say(w, k, text);
}

fn bump(w: &mut World, k: &Kept) {
    let n = w.peek(k.lang.rev).unwrap_or(0);
    w.set(k.lang.rev, n + 1);
}

/// The commands of `language`: what the user set, else the usual programs.
fn tools_of(w: &World, k: &Kept, language: &str) -> LangTools {
    w.peek(k.tools)
        .and_then(|t| t.get(language).cloned())
        .unwrap_or_else(|| LangTools::for_language(language))
}

/// A command field's text as a command: a JSON list, executable first; empty or `[]` disables.
pub(crate) fn parse_command(text: &str) -> Result<Vec<Arc<str>>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let list: Vec<String> = serde_json::from_str(text)
        .map_err(|_| "Use a JSON array such as [\"rust-analyzer\"]".to_string())?;
    if list.len() > MAX_ARGS
        || list
            .iter()
            .any(|a| a.len() > MAX_ARG_BYTES || a.contains('\0'))
    {
        return Err("Tool configuration is too long".into());
    }
    Ok(list.into_iter().map(Arc::from).collect())
}

fn show_command(command: &[Arc<str>]) -> String {
    serde_json::to_string(&command.iter().map(|a| &**a).collect::<Vec<&str>>())
        .unwrap_or_else(|_| "[]".into())
}

/// The commands as the panel's fields hold them now (kept as the language's settings), or as they
/// were kept when the panel is not built.
fn commands(w: &mut World, k: &Kept, language: &str) -> Result<LangTools, String> {
    let fields = k.lang.fields.get();
    if fields[0] == NIL {
        return Ok(tools_of(w, k, language));
    }
    let read = |w: &World, f: NodeIdx| parse_command(w.field_text(f).unwrap_or(""));
    let tools = LangTools {
        server: read(w, fields[0])?,
        formatter: read(w, fields[1])?,
        linter: read(w, fields[2])?,
    };
    let mut all = w.peek(k.tools).map(|t| (*t).clone()).unwrap_or_default();
    if all.len() < 32 || all.contains_key(language) {
        all.insert(Arc::from(language), tools.clone());
        w.set(k.tools, Rc::new(all));
    }
    Ok(tools)
}

fn fail(w: &mut World, k: &Kept, r: Result<(), String>) {
    if let Err(why) = r {
        message(w, k, &why);
    }
}

/// "Connect / Restart": the language server of the active file's language is started.
pub(crate) fn connect(w: &mut World, k: &Rc<Kept>) {
    let r = (|| -> Result<(), String> {
        let t = target(w, k)?;
        let tools = commands(w, k, t.language)?;
        if tools.server.is_empty() {
            return Err("Enter the installed language server command".to_string());
        }
        let old = k.lang.sessions.borrow_mut().remove(&t.key);
        match old {
            Some(old) => w.forget_run(old.run),
            None if k.lang.sessions.borrow().len() >= MAX_SERVERS => {
                return Err("Disconnect an unused language server first (limit: 4)".into());
            }
            None => {}
        }
        let run = w.run(
            Some(k.item),
            None,
            &IdeRun::Connect {
                file: t.file,
                language: Arc::from(t.language),
                command: tools.server,
            }
            .spec(),
        );
        k.lang.sessions.borrow_mut().insert(
            t.key,
            Session {
                run,
                ready: false,
                formatting: false,
            },
        );
        bump(w, k);
        message(w, k, "Starting language server…");
        Ok(())
    })();
    fail(w, k, r);
}

/// "Disconnect": the server goes; editing and colours stay.
pub(crate) fn disconnect(w: &mut World, k: &Rc<Kept>) {
    let r = (|| -> Result<(), String> {
        let t = target(w, k)?;
        if let Some(s) = k.lang.sessions.borrow_mut().remove(&t.key) {
            w.forget_run(s.run);
        }
        forget_found(w, k, &t.key);
        bump(w, k);
        message(w, k, "Disconnected");
        Ok(())
    })();
    fail(w, k, r);
}

/// What the server of `key` found is no longer shown.
fn forget_found(w: &mut World, k: &Kept, key: &str) {
    let files: Vec<Arc<str>> = k
        .lang
        .diagnostics
        .borrow()
        .keys()
        .filter(|f| key_for(w, k, f).is_none_or(|of| *of == *key))
        .cloned()
        .collect();
    for f in files {
        k.lang.diagnostics.borrow_mut().remove(&f);
        if let Some(doc) = k.docs.doc(&f) {
            editor::mark_lines(w, &doc, Vec::new());
        }
    }
}

/// A tab closed: what was found in its file goes.
pub(crate) fn closed(w: &mut World, k: &Kept, source: &str) {
    if k.lang.diagnostics.borrow_mut().remove(source).is_some() {
        bump(w, k);
    }
    if w.peek(k.lang.offer)
        .flatten()
        .is_some_and(|o| &*o.file == source)
    {
        w.set(k.lang.offer, None);
    }
}

/// The connected, ready session of `key`: whether it formats.
fn ready(k: &Kept, key: &str) -> Result<bool, String> {
    let sessions = k.lang.sessions.borrow();
    let s = sessions
        .get(key)
        .ok_or("Connect the installed language server first")?;
    if !s.ready {
        return Err("Language server is not ready; connect or restart it".into());
    }
    Ok(s.formatting)
}

/// Tells the server what the active file holds now.
fn sync(w: &mut World, k: &Rc<Kept>) {
    let Ok(t) = target(w, k) else {
        return;
    };
    if ready(k, &t.key).is_err() {
        return;
    }
    let Ok((text, _)) = text_of(&t) else {
        return;
    };
    if let Some(old) = k.lang.synced.take() {
        w.forget_run(old);
    }
    let id = w.run(
        Some(k.item),
        None,
        &IdeRun::Sync {
            file: t.file,
            language: Arc::from(t.language),
            text,
        }
        .spec(),
    );
    k.lang.synced.set(Some(id));
}

/// Starts request `run` for target `t` and hands its end to `done` — unless another request is
/// under way, or the text changed meanwhile.
fn request(
    w: &mut World,
    k: &Rc<Kept>,
    t: &Target,
    revision: u64,
    run: IdeRun,
    waiting: &str,
    done: impl FnOnce(&mut World, &Rc<Kept>, &Rc<RefCell<Doc>>, &RunState) -> Result<(), String>
    + 'static,
) -> Result<(), String> {
    if k.lang.busy.get().is_some() {
        return Err("Wait for the current language requests".into());
    }
    let id = w.run(Some(k.item), None, &run.spec());
    k.lang.busy.set(Some(id));
    message(w, k, waiting);
    let (k2, doc) = (k.clone(), t.doc.clone());
    w.on_run_end(id, move |w, state| {
        if k2.lang.busy.get() == Some(id) {
            k2.lang.busy.set(None);
        }
        let r = match state {
            RunState::Failed(why) => Err(why.to_string()),
            RunState::Stopped(_) => Err("Stopped".to_string()),
            _ if doc.borrow().revision != revision => {
                Err("The file changed while the tool was running; run it again".to_string())
            }
            _ => done(w, &k2, &doc, state),
        };
        fail(w, &k2, r);
        w.forget_run(id);
    });
    Ok(())
}

fn ranges(edits: &[TextEdit]) -> Vec<(Range<usize>, String)> {
    edits
        .iter()
        .map(|e| (e.range.clone(), e.text.to_string()))
        .collect()
}

/// "Complete" (Ctrl+Space): the connected server offers what completes the text at the caret.
pub(crate) fn complete(w: &mut World, k: &Rc<Kept>) {
    let r = (|| -> Result<(), String> {
        let t = target(w, k)?;
        ready(k, &t.key)?;
        let (text, revision) = text_of(&t)?;
        let at = t.doc.borrow().caret(k.item).map_or(0, |c| c.at) as u64;
        let file = t.file.clone();
        let run = IdeRun::Complete {
            file: t.file.clone(),
            language: Arc::from(t.language),
            text,
            at,
        };
        request(
            w,
            k,
            &t,
            revision,
            run,
            "Waiting for language server…",
            move |w, k, _doc, state| {
                let items = state
                    .reply()
                    .and_then(|r| r.get::<Completions>())
                    .map(|c| c.0.clone())
                    .unwrap_or_default();
                if items.is_empty() {
                    w.set(k.lang.offer, None);
                    return Err("No completions".into());
                }
                w.set(
                    k.lang.offer,
                    Some(Rc::new(Offer {
                        file,
                        revision,
                        items,
                    })),
                );
                message(w, k, "Choose a completion");
                Ok(())
            },
        )
    })();
    fail(w, k, r);
}

/// A completion was chosen: its edits are applied if the text is still the one asked about.
pub(crate) fn choose(w: &mut World, k: &Rc<Kept>, i: usize) {
    let Some(offer) = w.peek(k.lang.offer).flatten() else {
        return;
    };
    w.set(k.lang.offer, None);
    let Some(doc) = k.docs.doc(&offer.file) else {
        return;
    };
    let (Some(item), true) = (offer.items.get(i), doc.borrow().revision == offer.revision) else {
        return message(w, k, "Completion expired; request it again");
    };
    editor::apply_edits(w, &doc, k.item, &ranges(&item.edits));
    message(w, k, "");
    state::focus_editor(w, k);
}

/// "Format" (Ctrl+Shift+I): the server formats when it can, else the formatter command does;
/// `command_only`: always the command. One undo step; saving writes it to disk.
pub(crate) fn format(w: &mut World, k: &Rc<Kept>, command_only: bool) {
    const APPLIED: &str = "Applied to buffer · Save writes it to disk · Undo restores it";
    let r = (|| -> Result<(), String> {
        let t = target(w, k)?;
        let (text, revision) = text_of(&t)?;
        if !command_only && ready(k, &t.key) == Ok(true) {
            let run = IdeRun::Format {
                file: t.file.clone(),
                language: Arc::from(t.language),
                text,
            };
            let item = k.item;
            return request(
                w,
                k,
                &t,
                revision,
                run,
                "Waiting for language server…",
                move |w, k, doc, state| {
                    let edits = state
                        .reply()
                        .and_then(|r| r.get::<Edits>())
                        .map(|e| e.0.clone())
                        .unwrap_or_default();
                    if !edits.is_empty() {
                        editor::apply_edits(w, doc, item, &ranges(&edits));
                    }
                    message(w, k, APPLIED);
                    Ok(())
                },
            );
        }
        let tools = commands(w, k, t.language)?;
        if tools.formatter.is_empty() {
            return Err("No formatter is configured for this file's language".to_string());
        }
        let run = IdeRun::Tool {
            file: t.file.clone(),
            command: tools.formatter,
            text: text.clone(),
        };
        let item = k.item;
        request(
            w,
            k,
            &t,
            revision,
            run,
            "Running installed tool…",
            move |w, k, doc, state| {
                let out = state
                    .reply()
                    .and_then(|r| r.get::<ToolOutput>())
                    .ok_or("The formatter's output did not arrive")?;
                if !out.success {
                    return Err(format!(
                        "Formatter failed: {}",
                        out.stderr.lines().next().unwrap_or("no message")
                    ));
                }
                if *out.stdout != *text {
                    let len = doc.borrow().rope.len_chars();
                    editor::apply_edits(w, doc, item, &[(0..len, out.stdout.to_string())]);
                }
                message(w, k, APPLIED);
                Ok(())
            },
        )
    })();
    fail(w, k, r);
}

/// "Run linter": the linter command reads the text, and what it writes is shown.
pub(crate) fn lint(w: &mut World, k: &Rc<Kept>) {
    let r = (|| -> Result<(), String> {
        let t = target(w, k)?;
        let (text, revision) = text_of(&t)?;
        let tools = commands(w, k, t.language)?;
        if tools.linter.is_empty() {
            return Err("No linter is configured for this file's language".to_string());
        }
        let run = IdeRun::Tool {
            file: t.file.clone(),
            command: tools.linter,
            text,
        };
        request(
            w,
            k,
            &t,
            revision,
            run,
            "Running installed tool…",
            move |w, k, _doc, state| {
                let out = state
                    .reply()
                    .and_then(|r| r.get::<ToolOutput>())
                    .ok_or("The linter's output did not arrive")?;
                let mut said = out.stdout.to_string();
                if !out.stderr.is_empty() {
                    if !said.is_empty() && !said.ends_with('\n') {
                        said.push('\n');
                    }
                    said.push_str(&out.stderr);
                }
                w.set(k.lang.output, Arc::from(said));
                message(
                    w,
                    k,
                    if out.success {
                        "Linter finished"
                    } else {
                        "Linter reported problems"
                    },
                );
                Ok(())
            },
        )
    })();
    fail(w, k, r);
}

/// Something a connected server said.
fn on_event(w: &mut World, k: &Rc<Kept>, key: &str, ev: ServerEvent) {
    match ev {
        ServerEvent::Ready { formatting } => {
            if let Some(s) = k.lang.sessions.borrow_mut().get_mut(key) {
                s.ready = true;
                s.formatting = formatting;
            }
            message(
                w,
                k,
                "Connected · Ctrl+Space completes · Ctrl+Shift+I formats",
            );
            sync(w, k);
        }
        ServerEvent::Diagnostics { file, items } => {
            if let Some(doc) = k.docs.doc(&file) {
                editor::mark_lines(
                    w,
                    &doc,
                    items.iter().map(|d| (d.line, d.message.clone())).collect(),
                );
            }
            message(w, k, &format!("Connected · {} diagnostics", items.len()));
            k.lang.diagnostics.borrow_mut().insert(file, Rc::new(items));
        }
    }
    bump(w, k);
}

/// What the language tools do whether or not the IDE has rows: they hear their servers, and tell
/// a connected one of edits.
pub(crate) fn wire(w: &mut World, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.effect(move |w| {
        w.get(k1.lang.rev);
        let runs: Vec<(Arc<str>, MutationId)> = k1
            .lang
            .sessions
            .borrow()
            .iter()
            .map(|(key, s)| (key.clone(), s.run))
            .collect();
        for (key, run) in runs {
            let Some(state) = w.run_state(run) else {
                continue;
            };
            let events: Vec<ServerEvent> = state
                .progress()
                .and_then(|p| p.partial.as_ref())
                .and_then(|r| r.get::<Arc<Mailbox<ServerEvent>>>())
                .map(|m| m.take())
                .unwrap_or_default();
            let k2 = k1.clone();
            w.untrack(|w| {
                for ev in events {
                    on_event(w, &k2, &key, ev);
                }
                if !state.running() {
                    k2.lang.sessions.borrow_mut().remove(&key);
                    forget_found(w, &k2, &key);
                    let why = if let RunState::Failed(why) = &state {
                        why.to_string()
                    } else {
                        "The language server stopped".to_string()
                    };
                    message(w, &k2, &why);
                    w.forget_run(run);
                    bump(w, &k2);
                }
            });
        }
    });
    let k1 = k.clone();
    w.effect(move |w| {
        w.get(k1.lang.rev);
        let Some(source) = w.get(k1.active) else {
            return;
        };
        let Some(doc) = k1.docs.doc(&source) else {
            return;
        };
        let connected = key_for(w, &k1, &source).is_some_and(|key| ready(&k1, &key).is_ok());
        if !connected {
            return;
        }
        let p = editor::pulse(w, &doc);
        w.get(p);
        let k2 = k1.clone();
        w.untrack(|w| {
            if let Some(id) = k2.lang.sync_timer.take() {
                w.cancel_timer(id);
            }
            let k3 = k2.clone();
            let id = w.after(SYNC_AFTER_NS, move |w: &mut World| {
                k3.lang.sync_timer.set(None);
                sync(w, &k3);
            });
            k2.lang.sync_timer.set(Some(id));
        });
    });
}

fn severity(n: u8) -> &'static str {
    match n {
        1 => "Error",
        2 => "Warning",
        3 => "Information",
        _ => "Hint",
    }
}

/// The completions a server offered, as a row of choices above the text.
pub(crate) fn offer_bar(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(offer) = w.get(k1.lang.offer) else {
            return;
        };
        let row = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0).clip(),
            Visual::NONE,
        );
        look::label(w, row, SMALL, MUTED, "Complete with:");
        for (i, c) in offer.items.iter().take(MAX_OFFERED).enumerate() {
            let k2 = k1.clone();
            look::button(w, row, &c.label, move |w| choose(w, &k2, i));
        }
        let k2 = k1.clone();
        look::button(w, row, "Cancel completion", move |w| {
            w.set(k2.lang.offer, None)
        });
    });
}

/// The language tools' panel: the three commands of the active file's language, what to do with
/// them, and what they found.
pub(crate) fn panel(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    look::paragraph(
        w,
        parent,
        SMALL,
        MUTED,
        "Installed tools · executable and arguments as a JSON array · [] disables a command. Use PATH names or full paths; Lince downloads nothing.",
    );
    let active = w.get(k.active);
    let found = active
        .as_ref()
        .and_then(|a| {
            w.peek(k.tabs)
                .and_then(|t| t.iter().find(|t| t.source == *a).cloned())
        })
        .and_then(|t| language_of(&t.name).map(|l| (t, l)));
    let Some((tab, language)) = found else {
        look::label(
            w,
            parent,
            BODY,
            INK,
            "Open a supported file to configure its language",
        );
        return;
    };
    look::label(w, parent, BODY, INK, &format!("Language: {language}"));
    let tools = tools_of(w, k, language);
    let mut fields = [NIL; 3];
    for (i, (caption, command)) in [
        ("Language server", &tools.server),
        ("Formatter (text through stdin)", &tools.formatter),
        ("Linter (text through stdin)", &tools.linter),
    ]
    .into_iter()
    .enumerate()
    {
        let row = look::row(w, parent, 8.0);
        let l = w.label(
            row,
            LayoutStyle::default().w(Sizing::Fixed(220.0)),
            look::text(SMALL, INK),
            caption,
        );
        w.semantics(
            l,
            Semantics {
                role: Role::Label,
                ..Default::default()
            },
        );
        fields[i] = look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
            caption,
            &show_command(command),
            MAX_ARGS * 256,
        );
    }
    k.lang.fields.set(fields);
    let k1 = k.clone();
    w.on_cleanup(move |_w| {
        if k1.lang.fields.get() == fields {
            k1.lang.fields.set([NIL; 3]);
        }
    });
    let row = look::row(w, parent, 12.0);
    let k1 = k.clone();
    look::button(w, row, "Connect / Restart", move |w| connect(w, &k1));
    let k1 = k.clone();
    look::button(w, row, look::tr(look::Tr::Disconnect), move |w| {
        disconnect(w, &k1)
    });
    let k1 = k.clone();
    look::button(w, row, "Format with command", move |w| format(w, &k1, true));
    let k1 = k.clone();
    look::button(w, row, "Run linter", move |w| lint(w, &k1));
    let m = k.lang.message;
    look::status(w, parent, "Language tools status", move |w| w.get(m));
    let found = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(120.0))
            .scroll_y(),
        look::field_visual(),
    );
    let k1 = k.clone();
    let file = tab.source;
    w.effect(move |w| {
        w.get(k1.lang.rev);
        let items = k1
            .lang
            .diagnostics
            .borrow()
            .get(&file)
            .cloned()
            .unwrap_or_default();
        for d in items.iter().take(MAX_LISTED) {
            let (k2, line) = (k1.clone(), d.line as usize);
            look::button(
                w,
                found,
                &format!(
                    "Line {}: {}: {}",
                    d.line + 1,
                    severity(d.severity),
                    d.message.lines().next().unwrap_or("")
                ),
                move |w| {
                    if let Some((_, doc)) = k2.current(w) {
                        editor::go_to_line(w, &doc, k2.item, line);
                        state::focus_editor(w, &k2);
                    }
                },
            );
        }
        let out = w.get(k1.lang.output);
        if !out.is_empty() {
            look::paragraph(w, found, SMALL, INK, &out);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_field_reads_a_json_list_and_says_what_is_wrong() {
        assert_eq!(parse_command("  "), Ok(Vec::new()));
        assert_eq!(parse_command("[]"), Ok(Vec::new()));
        assert_eq!(
            parse_command("[\"rustfmt\", \"--emit\", \"stdout\"]"),
            Ok(vec![
                Arc::from("rustfmt"),
                Arc::from("--emit"),
                Arc::from("stdout")
            ])
        );
        assert!(parse_command("rustfmt --emit stdout").is_err());
        assert!(parse_command(&format!("[{}]", vec!["\"a\""; MAX_ARGS + 1].join(","))).is_err());
        let kept = vec![Arc::<str>::from("shellcheck"), Arc::from("-")];
        assert_eq!(parse_command(&show_command(&kept)), Ok(kept));
        assert_eq!(
            &*key_of("rust", "file:0123456789abcdef0123456789abcdef/src/a.rs"),
            "rust\nfile:0123456789abcdef0123456789abcdef"
        );
    }
}
