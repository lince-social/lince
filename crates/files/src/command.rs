use crate::credits;
use crate::runs::{Ask, CommandRunInfo, Created, FilesRun, OutputView, mailbox};
use crate::runs::{CommandLanguage, CommandSettings};
use lince_content::bus::{MutationId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::{ItemId, Mods};
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::look::{self, BODY, INK};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

pub const SIZE: [f32; 2] = [620.0, 640.0];
pub const MAX_SCRIPT_CHARS: usize = 65_536;
pub const MAX_CWD_BYTES: usize = 4096;
pub const COMMANDS: &str = r#"{"source":"record","where":[{"kind_eq":"command"}],"fields":["uid","head","slug","body"],"limit":null}"#;
const TERM_FG: u32 = rgba(220, 222, 228, 255);
const TERM_BG: u32 = rgba(0, 0, 0, 255);
const READY: &str = "Ready · removing this Castle keeps commands running";
const FIND_HINT: &str =
    "Enter opens the first match. Create saves a new Command without running it.";
const NOTE: f32 = look::SMALL;
const STATUS: f32 = 12.0;
const EDITOR: f32 = 22.0;
const LINE_H: f32 = 36.0;
const CODE: f32 = 14.0;
const SCRIPT_HEIGHT: f32 = 208.0;

fn status_line(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(STATUS, INK),
        f,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    n
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandDef {
    pub record: Option<RecordId>,
    pub sub: SubId,
    pub cwd: Arc<str>,
    pub show_output: bool,
}

impl CommandDef {
    pub fn new(record: Option<RecordId>, sub: SubId) -> CommandDef {
        CommandDef {
            record,
            sub,
            cwd: Arc::from("~"),
            show_output: true,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Status {
    Message(Arc<str>),
    Run { id: Arc<str>, pending: &'static str },
}

struct Kept {
    item: ItemId,
    sub: SubId,
    record: Signal<Option<RecordId>>,
    cwd: RefCell<Arc<str>>,
    cwd_rev: Signal<u32>,
    show_output: Signal<bool>,
    status: Signal<Status>,
    runs: Signal<Rc<Vec<CommandRunInfo>>>,
    open: Signal<Rc<Vec<Arc<str>>>>,
    history: Cell<Option<MutationId>>,
    history_rev: Signal<u32>,
    outputs: RefCell<FxHashMap<Arc<str>, MutationId>>,
    input: RefCell<FxHashMap<Arc<str>, VecDeque<String>>>,
    outputs_rev: Signal<u32>,
    starting: Signal<bool>,
    creating: Signal<bool>,
    visit: Cell<u64>,
    find_text: RefCell<Arc<str>>,
    find_slug: RefCell<Arc<str>>,
    find_script: RefCell<Arc<str>>,
    previous: Cell<Option<RecordId>>,
    script_field: Cell<NodeIdx>,
}

pub type Close = Rc<dyn Fn(&mut World, ItemId)>;

#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
    close: RefCell<Option<Close>>,
    resized: RefCell<Option<Close>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("command::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &CommandDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            item,
            sub: def.sub,
            record: w.signal(def.record),
            cwd: RefCell::new(def.cwd.clone()),
            cwd_rev: w.signal(0),
            show_output: w.signal(def.show_output),
            status: w.signal(Status::Message(READY.into())),
            runs: w.signal(Rc::new(Vec::new())),
            open: w.signal(Rc::new(Vec::new())),
            history: Cell::new(None),
            history_rev: w.signal(0),
            outputs: RefCell::default(),
            input: RefCell::default(),
            outputs_rev: w.signal(0),
            starting: w.signal(false),
            creating: w.signal(false),
            visit: Cell::new(0),
            find_text: RefCell::new(Arc::from("")),
            find_slug: RefCell::new(Arc::from("")),
            find_script: RefCell::new(Arc::from("")),
            previous: Cell::new(None),
            script_field: Cell::new(NIL),
        })
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<CommandDef> {
        let k = self.kept.get(w, item)?;
        Some(CommandDef {
            record: w.peek(k.record)?,
            sub: k.sub,
            cwd: k.cwd.borrow().clone(),
            show_output: w.peek(k.show_output)?,
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }

    pub fn set_close(&self, close: Close) {
        *self.close.borrow_mut() = Some(close);
    }

    pub fn set_resized(&self, resized: Close) {
        *self.resized.borrow_mut() = Some(resized);
    }

    fn close(&self, w: &mut World, item: ItemId) {
        let close = self.close.borrow().clone();
        match close {
            Some(f) => f(w, item),
            None => w.remove(&[item]),
        }
    }
}

fn say(w: &mut World, k: &Kept, msg: impl Into<Arc<str>>) {
    w.set(k.status, Status::Message(msg.into()));
}

fn status(w: &mut World, k: &Kept) -> Arc<str> {
    match w.get(k.status) {
        Status::Message(text) => text,
        Status::Run { id, pending } => {
            let runs = w.get(k.runs);
            match runs.iter().find(|run| run.id == id) {
                Some(run) if run.finished_ms.is_some() => outcome(run).into(),
                Some(_) => pending.into(),
                None => READY.into(),
            }
        }
    }
}

fn bump(w: &mut World, s: Signal<u32>) {
    let v = w.peek(s).unwrap_or(0);
    w.set(s, v.wrapping_add(1));
}

pub fn time_text(ms: u64, offset_s: i32) -> String {
    let local = (ms.min(i64::MAX as u64) as i64).saturating_add(i64::from(offset_s) * 1000);
    let secs = local.div_euclid(1000).rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02}",
        crate::explorer::date_text(local),
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

fn outcome(run: &CommandRunInfo) -> String {
    match (&run.finished_ms, &run.error) {
        (None, _) => "Running".to_string(),
        (Some(_), Some(error)) => error.to_string(),
        (Some(_), None) => format!(
            "Exit {}",
            run.exit_code.map_or("unknown".into(), |c| c.to_string())
        ),
    }
}

pub fn caption(run: &CommandRunInfo, offset_s: i32) -> String {
    let status = outcome(run);
    let interrupted = run
        .error
        .as_ref()
        .is_some_and(|e| e.starts_with("Interrupted"));
    let duration = run
        .finished_ms
        .filter(|_| !interrupted)
        .map(|f| {
            format!(
                " · {:.1}s",
                f.saturating_sub(run.started_ms) as f64 / 1000.0
            )
        })
        .unwrap_or_default();
    format!(
        "{} · {status}{duration}",
        time_text(run.started_ms, offset_s)
    )
}

fn commands(w: &mut World, sub: SubId) -> Vec<(RecordId, Arc<str>, Arc<str>)> {
    let (head, slug) = (w.schema.id("head"), w.schema.id("slug"));
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let text = |w: &mut World, r: RecordId, f: Option<u32>| match f.map(|f| w.cell(r, f)) {
        Some(Value::None) | None => Arc::from(""),
        Some(v) => v.display(),
    };
    let mut out: Vec<(RecordId, Arc<str>, Arc<str>)> = keys
        .into_iter()
        .map(|key| recs.get(&key).copied().unwrap_or(key))
        .map(|r| (r, text(w, r, head), text(w, r, slug)))
        .collect();
    out.sort_by(|a, b| {
        a.1.to_lowercase()
            .cmp(&b.1.to_lowercase())
            .then(a.0.cmp(&b.0))
    });
    out
}

pub type LanguageState = Signal<Result<Option<CommandSettings>, Arc<str>>>;

#[derive(Default)]
struct Languages(RefCell<FxHashMap<RecordId, LanguageState>>);

pub fn select_language(
    w: &mut World,
    record: RecordId,
    state: LanguageState,
    choice: Option<CommandLanguage>,
) {
    w.set(state, Ok(None));
    let id = w.run(
        None,
        Some(record),
        &FilesRun::CommandLanguage { select: choice }.spec(),
    );
    w.on_run_end(id, move |w, result| {
        let answer = match result {
            RunState::Failed(why) => Err(why.clone()),
            _ => result
                .reply()
                .and_then(|r| r.get::<CommandSettings>())
                .copied()
                .map(Some)
                .ok_or_else(|| Arc::from("Command language unavailable")),
        };
        w.set(state, answer);
        w.forget_run(id);
    });
}

pub fn language_settings(w: &mut World, record: RecordId) -> LanguageState {
    let shared = w.ext::<Languages>().unwrap_or_else(|| {
        let shared = Rc::new(Languages::default());
        w.set_ext(shared.clone());
        shared
    });
    if let Some(state) = shared.0.borrow().get(&record) {
        return *state;
    }
    let root = w.rt().root();
    let state = w.within(root, |w| w.signal(Ok(None)));
    shared.0.borrow_mut().insert(record, state);
    select_language(w, record, state, None);
    state
}

fn run(w: &mut World, k: &Rc<Kept>) {
    let Some(record) = w.peek(k.record).flatten() else {
        return;
    };
    if let Some(languages) = w.ext::<Languages>()
        && let Some(state) = languages.0.borrow().get(&record)
        && !matches!(w.peek(*state), Some(Ok(Some(_))))
    {
        return say(w, k, "Wait for the Command language to load before running");
    }
    if w.peek(k.starting) != Some(false)
        || w.peek(k.runs)
            .is_some_and(|r| r.iter().any(|r| r.finished_ms.is_none()))
    {
        return;
    }
    let field = k.script_field.get();
    if field != NIL
        && w.fields
            .get(&field)
            .is_some_and(|fs| fs.field.is_composing())
    {
        return say(w, k, "Finish typing or pasting before running");
    }
    let script = if field != NIL {
        w.field_text(field).unwrap_or_default().to_string()
    } else if let Some(body) = w.schema.id("body") {
        w.store.peek(record, body).display().to_string()
    } else {
        return say(w, k, "The Command body is unavailable");
    };
    let cwd = k.cwd.borrow().clone();
    if cwd.len() > MAX_CWD_BYTES {
        return say(
            w,
            k,
            format!("Shorten the working directory to {MAX_CWD_BYTES} bytes or less."),
        );
    }
    let id = w.run(
        Some(k.item),
        Some(record),
        &FilesRun::CommandStart {
            script: script.into(),
            cwd,
        }
        .spec(),
    );
    w.set(k.starting, true);
    say(w, k, "Sending…");
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if w.rt_ref().signal_alive(k.starting.id) {
            w.set(k.starting, false);
        }
        if !w.rt_ref().signal_alive(k.status.id) || w.peek(k.record).flatten() != Some(record) {
            w.forget_run(id);
            return;
        }
        match state {
            RunState::Done(reply) => {
                if let Some(started) = reply.as_ref().and_then(|r| r.get::<CommandRunInfo>()) {
                    let mut runs = w.peek(k.runs).map(|r| r.to_vec()).unwrap_or_default();
                    if !runs.iter().any(|r| r.id == started.id) {
                        runs.insert(0, started.clone());
                        w.set(k.runs, Rc::new(runs));
                    }
                    w.set(
                        k.status,
                        Status::Run {
                            id: started.id.clone(),
                            pending: "Running on this machine",
                        },
                    );
                    if w.peek(k.show_output).unwrap_or(false) {
                        set_open(w, &k, &started.id, true);
                    }
                } else {
                    say(w, &k, "The Command start result is missing");
                }
            }
            RunState::Failed(why) => say(w, &k, why.clone()),
            _ => {}
        }
        w.forget_run(id);
    });
}

fn stop(w: &mut World, k: &Rc<Kept>, run: &Arc<str>) {
    let Some(record) = w.peek(k.record).flatten() else {
        return;
    };
    let id = w.run(
        Some(k.item),
        Some(record),
        &FilesRun::CommandStop { run: run.clone() }.spec(),
    );
    say(w, k, "Sending…");
    let k = k.clone();
    let run = run.clone();
    w.on_run_end(id, move |w, state| {
        if w.rt_ref().signal_alive(k.status.id) && w.peek(k.record).flatten() == Some(record) {
            match state {
                RunState::Failed(why) => say(w, &k, why.clone()),
                _ => w.set(
                    k.status,
                    Status::Run {
                        id: run,
                        pending: "Stop requested",
                    },
                ),
            }
        }
        w.forget_run(id);
    });
}

pub const MAX_PASTE_BYTES: usize = 1024 * 1024 - 16;

pub fn paste_input(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r")
}

fn paste(
    w: &mut World,
    k: &Rc<Kept>,
    run: &Arc<str>,
    term: NodeIdx,
    note: Arc<str>,
    told: Signal<Option<(Arc<str>, Arc<str>)>>,
) {
    let tell = move |w: &mut World, over: Arc<str>, said: &str| {
        if w.rt_ref().signal_alive(told.id) {
            w.set(told, Some((over, Arc::from(said))));
        }
    };
    if w.peek(k.record).flatten().is_none() {
        return;
    }
    if &*note != crate::runs::OUTPUT_FOLLOWING {
        return tell(w, note, "This output is read-only");
    }
    let (k, run) = (k.clone(), run.clone());
    w.paste_as(
        term,
        &["text/plain;charset=utf-8", "text/plain"],
        move |w, mime, bytes| {
            let text = if mime.is_empty() {
                None
            } else {
                std::str::from_utf8(&bytes).ok()
            };
            let Some(text) = text else {
                return tell(w, note.clone(), "Clipboard is unavailable");
            };
            if text.len() > MAX_PASTE_BYTES {
                return tell(w, note.clone(), "Paste is too large (1 MiB maximum)");
            }
            if text.is_empty() {
                return;
            }
            send_input(w, &k, &run, paste_input(text), note.clone(), told);
        },
    );
}

fn send_input(
    w: &mut World,
    k: &Rc<Kept>,
    run: &Arc<str>,
    text: String,
    note: Arc<str>,
    told: Signal<Option<(Arc<str>, Arc<str>)>>,
) {
    let Some(record) = w.peek(k.record).flatten() else {
        return;
    };
    if let Some(queue) = k.input.borrow_mut().get_mut(run) {
        if let Some(last) = queue.back_mut()
            && last.len() + text.len() <= MAX_PASTE_BYTES
        {
            last.push_str(&text);
        } else {
            queue.push_back(text);
        }
        return;
    }
    k.input.borrow_mut().insert(run.clone(), VecDeque::new());
    write_input(w, k.clone(), record, run.clone(), text, note, told);
}

fn write_input(
    w: &mut World,
    k: Rc<Kept>,
    record: RecordId,
    run: Arc<str>,
    text: String,
    note: Arc<str>,
    told: Signal<Option<(Arc<str>, Arc<str>)>>,
) {
    let visit = k.visit.get();
    let id = w.run(
        Some(k.item),
        Some(record),
        &FilesRun::CommandInput {
            run: run.clone(),
            text: text.into(),
        }
        .spec(),
    );
    w.on_run_end(id, move |w, state| {
        w.forget_run(id);
        if visit != k.visit.get() {
            return;
        }
        let next = k
            .input
            .borrow_mut()
            .get_mut(&run)
            .and_then(VecDeque::pop_front);
        if matches!(state, RunState::Done(_))
            && let Some(text) = next
        {
            return write_input(w, k, record, run, text, note, told);
        }
        k.input.borrow_mut().remove(&run);
        if let RunState::Failed(why) = state
            && w.rt_ref().signal_alive(told.id)
        {
            w.set(told, Some((note, why.clone())));
        }
    });
}

pub fn key_input(ks: u32, mods: Mods) -> Option<String> {
    let seq = match ks {
        keysym::RETURN => "\r",
        keysym::BACKSPACE => "\x7f",
        keysym::TAB => "\t",
        keysym::ESCAPE => "\x1b",
        keysym::UP => "\x1b[A",
        keysym::DOWN => "\x1b[B",
        keysym::RIGHT => "\x1b[C",
        keysym::LEFT => "\x1b[D",
        keysym::HOME => "\x1b[H",
        keysym::END => "\x1b[F",
        keysym::PAGE_UP => "\x1b[5~",
        keysym::PAGE_DOWN => "\x1b[6~",
        keysym::DELETE => "\x1b[3~",
        k if mods.has(Mods::CTRL) && (0x61..=0x7a).contains(&k) => {
            return char::from_u32(k - 0x60).map(String::from);
        }
        _ => return None,
    };
    Some(seq.to_string())
}

fn typing(
    w: &mut World,
    k: &Rc<Kept>,
    run: &Arc<str>,
    term: NodeIdx,
    note: Rc<dyn Fn(&mut World) -> Arc<str>>,
    told: Signal<Option<(Arc<str>, Arc<str>)>>,
) {
    let note2 = note.clone();
    let input: Rc<dyn Fn(&mut World, String)> = {
        let (k, run) = (k.clone(), run.clone());
        Rc::new(move |w: &mut World, text: String| {
            let now = w.untrack(|w| note(w));
            if &*now != crate::runs::OUTPUT_FOLLOWING {
                if w.rt_ref().signal_alive(told.id) {
                    w.set(told, Some((now, Arc::from("This output is read-only"))));
                }
                return;
            }
            w.term_follow(term);
            send_input(w, &k, &run, text, now, told);
        })
    };
    let h = w.rows.handlers.entry(term).or_default();
    h.focusable = true;
    let (i, k1, run1) = (input.clone(), k.clone(), run.clone());
    h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
        let (ctrl, shift) = (mods.has(Mods::CTRL), mods.has(Mods::SHIFT));
        if ctrl && shift && (ks == 0x43 || ks == keysym::LOWER_C) {
            let text: Vec<Arc<str>> = (0..u16::MAX)
                .map_while(|r| w.term_row_text(term, r))
                .collect();
            let text = text
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>()
                .join("\n");
            w.copy_text(text.trim_end());
            return true;
        }
        if shift && !ctrl && (ks == keysym::PAGE_UP || ks == keysym::PAGE_DOWN) {
            w.term_scroll_lines(term, if ks == keysym::PAGE_UP { -10 } else { 10 });
            return true;
        }
        if ctrl && shift && (ks == 0x56 || ks == keysym::LOWER_V) {
            let now = w.untrack(|w| note2(w));
            paste(w, &k1, &run1, term, now, told);
            return true;
        }
        if ctrl && ks == keysym::TAB {
            w.set_focus(None);
            return true;
        }
        match key_input(ks, mods) {
            Some(text) => {
                i(w, text);
                true
            }
            None => false,
        }
    }));
    let h = w.rows.handlers.entry(term).or_default();
    h.text = Some(Rc::new(move |w: &mut World, _n, text: &str| {
        input(w, paste_input(text));
        true
    }));
    let item = w.rows.item[term as usize];
    w.hit_dirty.insert(item);
}

fn set_open(w: &mut World, k: &Kept, run: &Arc<str>, on: bool) {
    let mut open = w.peek(k.open).map(|o| o.to_vec()).unwrap_or_default();
    open.retain(|r| r != run);
    if on {
        open.push(run.clone());
    } else if let Some(id) = k.outputs.borrow_mut().remove(run) {
        w.forget_run(id);
    }
    w.set(k.open, Rc::new(open));
    bump(w, k.outputs_rev);
}

fn show(w: &mut World, k: &Kept, record: Option<RecordId>) {
    k.visit.set(k.visit.get().wrapping_add(1));
    k.input.borrow_mut().clear();
    if let Some(id) = k.history.take() {
        w.forget_run(id);
    }
    let outputs: Vec<MutationId> = k.outputs.borrow_mut().drain().map(|(_, id)| id).collect();
    for id in outputs {
        w.forget_run(id);
    }
    w.set(k.runs, Rc::new(Vec::new()));
    w.set(k.open, Rc::new(Vec::new()));
    if record.is_none() {
        k.previous.set(w.peek(k.record).flatten());
    }
    w.set(k.record, record);
    say(w, k, READY);
    bump(w, k.history_rev);
}

pub fn command(store: Rc<Store>, def: CommandDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.kept(w, item, &def);
        let sub = k.sub;
        let fields: Vec<_> = ["head", "slug", "body"]
            .iter()
            .filter_map(|f| w.schema.id(f))
            .collect();
        w.open_query(
            item,
            sub,
            Arc::from(COMMANDS),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
        follow(w, &k);
        let s = store.clone();
        w.effect(move |w| {
            let _ = w.item_size(item);
            let resized = s.resized.borrow().clone();
            if let Some(f) = resized {
                w.untrack(|w| f(w, item));
            }
        });
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(8.0)
                .clip(),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        look::block_input(w, col);
        let body = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0),
            Visual::NONE,
        );
        let (k1, store) = (k.clone(), store.clone());
        w.effect(move |w| {
            let record = w.get(k1.record);
            let k = k1.clone();
            w.untrack(|w| match record {
                Some(record) => castle(w, body, &k, record),
                None => finder(w, body, &k, &store),
            });
        });
        let k2 = k.clone();
        w.on_cleanup(move |w| {
            if let Some(id) = k2.history.take() {
                w.forget_run(id);
            }
            let outputs: Vec<MutationId> =
                k2.outputs.borrow_mut().drain().map(|(_, id)| id).collect();
            for id in outputs {
                w.forget_run(id);
            }
            k2.script_field.set(NIL);
        });
    })
}

fn follow(w: &mut World, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.effect(move |w| {
        let (_, record) = (w.get(k1.history_rev), w.get(k1.record));
        w.untrack(|w| {
            if k1.history.get().is_none()
                && let Some(record) = record
            {
                k1.history.set(Some(w.run(
                    Some(k1.item),
                    Some(record),
                    &FilesRun::CommandHistory.spec(),
                )));
                bump(w, k1.history_rev);
            }
        });
    });
    let k2 = k.clone();
    w.effect(move |w| {
        let _ = w.get(k2.history_rev);
        let Some(state) = k2.history.get().and_then(|id| w.run_state(id)) else {
            return;
        };
        if let RunState::Failed(why) = &state {
            let why = why.clone();
            return w.untrack(|w| say(w, &k2, why));
        }
        let Some(newest) = mailbox::<Vec<CommandRunInfo>>(&state).and_then(|m| m.take().pop())
        else {
            return;
        };
        w.untrack(|w| w.set(k2.runs, Rc::new(newest)));
    });
    let k3 = k.clone();
    w.effect(move |w| {
        let (_, open, record) = (w.get(k3.outputs_rev), w.get(k3.open), w.get(k3.record));
        let Some(record) = record else { return };
        w.untrack(|w| {
            let missing: Vec<Arc<str>> = open
                .iter()
                .filter(|r| !k3.outputs.borrow().contains_key(*r))
                .cloned()
                .collect();
            for run in missing {
                let id = w.run(
                    Some(k3.item),
                    Some(record),
                    &FilesRun::CommandOutput { run: run.clone() }.spec(),
                );
                k3.outputs.borrow_mut().insert(run, id);
            }
        });
    });
}

const FORM_CAPTION: f32 = 14.0;
const FORM_FIELD: f32 = 34.0;

fn finder(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, store: &Rc<Store>) {
    look::heading(w, parent, "Find or create a Command");
    let content = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .gap(8.0)
            .scroll_y(),
        Visual::NONE,
    );
    let caption = |w: &mut World, parent: NodeIdx, s: &str| {
        let col = look::stack(w, parent);
        look::label(w, col, FORM_CAPTION, INK, s);
        col
    };
    let identity = look::wrap_row(w, content);
    let col = look::form_column(w, identity, 174.);
    look::label(w, col, FORM_CAPTION, INK, "Title");
    let initial = k.find_text.borrow().clone();
    let pair = look::column(w, col, 0.0);
    let title = look::input(
        w,
        pair,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .min_h(FORM_FIELD),
        "Title",
        &initial,
        256,
    );
    let col = look::form_column(w, identity, 150.);
    look::label(w, col, FORM_CAPTION, INK, "Slug");
    let initial = k.find_slug.borrow().clone();
    let slug = look::input(
        w,
        col,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .min_h(FORM_FIELD),
        "Slug",
        &initial,
        256,
    );
    let list = w.node(
        content,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let col = caption(w, content, "Shell script");
    let mono = TextStyle {
        face: w.mono_face,
        size: CODE,
        line_height: look::LINE_HEIGHT,
        colour: INK,
    };
    let script = w.field(
        col,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .min_h(140.0)
            .pad(6.0),
        look::field_visual(),
        mono,
        FieldBinding::Local,
        true,
    );
    w.semantics(
        script,
        Semantics {
            role: Role::TextInput,
            name: Some("Shell script".into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&script) {
        fs.field.max_chars = MAX_SCRIPT_CHARS;
    }
    let initial = k.find_script.borrow().clone();
    if !initial.is_empty() {
        w.set_field_text(script, &initial);
    }
    let k0 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(script).map(|(t, _)| t).unwrap_or_default();
        *k0.find_script.borrow_mut() = t;
    });
    let sub = k.sub;
    let k3 = k.clone();
    w.effect(move |w| {
        *k3.find_text.borrow_mut() = w.field_value(title).map(|(t, _)| t).unwrap_or_default();
        *k3.find_slug.borrow_mut() = w.field_value(slug).map(|(t, _)| t).unwrap_or_default();
    });
    let found = w.memo(move |w| {
        let head: Arc<str> = w.field_value(title).map(|(t, _)| t).unwrap_or_default();
        let slug_text: Arc<str> = w.field_value(slug).map(|(t, _)| t).unwrap_or_default();
        let (h, s) = (head.trim().to_lowercase(), slug_text.trim().to_lowercase());
        Rc::new(
            commands(w, sub)
                .into_iter()
                .filter(|(_, head, slug)| {
                    (h.is_empty() || head.to_lowercase().contains(&h))
                        && (s.is_empty() || slug.to_lowercase().contains(&s))
                })
                .take(20)
                .collect::<Vec<_>>(),
        )
    });
    let k4 = k.clone();
    let mut framed = false;
    w.effect(move |w| {
        let focus = w.focus_tracked();
        let inside = focus.is_some_and(|mut n| {
            for _ in 0..8 {
                let Some(&p) = w.rows.parent.get(n as usize) else {
                    return false;
                };
                if p == list {
                    return true;
                }
                if p == NIL {
                    return false;
                }
                n = p;
            }
            false
        });
        let open = focus == Some(title) || focus == Some(slug) || inside;
        if framed != open {
            framed = open;
            w.untrack(|w| {
                w.set_visual(
                    list,
                    if open {
                        Visual {
                            fill: look::PANEL,
                            border: look::LINE,
                            border_colour: look::ACCENT,
                            ..Visual::NONE
                        }
                    } else {
                        Visual::NONE
                    },
                );
                w.set_layout(
                    list,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .gap(4.0)
                        .pad(if open { 4.0 } else { 0.0 }),
                );
            });
        }
        if !open {
            return;
        }
        let all = w.read(found);
        let closed = w.store.subs.get(&sub).and_then(|s| s.closed.clone());
        let k = k4.clone();
        w.untrack(|w| {
            if let Some(reason) = closed {
                look::paragraph(
                    w,
                    list,
                    BODY,
                    INK,
                    &format!("Could not read Commands: {reason}"),
                );
            } else if all.is_empty() {
                look::paragraph(
                    w,
                    list,
                    BODY,
                    INK,
                    "No saved Command matches this title and slug.",
                );
            }
            for (record, head, slug) in all.iter() {
                let label = if slug.is_empty() {
                    head.to_string()
                } else {
                    format!("{head} — @{slug}")
                };
                let (k, record) = (k.clone(), *record);
                look::button(
                    w,
                    list,
                    &crate::explorer::cut(
                        if label.is_empty() {
                            "Untitled Command"
                        } else {
                            &label
                        },
                        96,
                    ),
                    move |w| show(w, &k, Some(record)),
                );
            }
        });
    });
    for f in [title, slug] {
        let k5 = k.clone();
        look::on_submit(w, f, move |w| {
            let first = w.untrack(|w| w.read(found)).first().map(|m| m.0);
            if let Some(record) = first {
                show(w, &k5, Some(record));
            }
        });
    }
    let k2 = k.clone();
    let hint = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(NOTE, INK),
        move |w| {
            let said = status(w, &k2);
            if &*said == READY {
                Arc::from(FIND_HINT)
            } else {
                said
            }
        },
    );
    w.semantics(
        hint,
        Semantics {
            role: Role::Label,
            name: Some("Command status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let row = look::row(w, parent, 8.0);
    let k1 = k.clone();
    look::action_button(
        w,
        row,
        "Create",
        k.creating,
        look::ActionStyle::Primary,
        move |w| create(w, &k1),
    );
    let (k6, store) = (k.clone(), store.clone());
    look::button(w, row, look::tr(look::Tr::Cancel), move |w| {
        match k6.previous.take() {
            Some(record) => show(w, &k6, Some(record)),
            None => store.close(w, k6.item),
        }
    });
}

fn create(w: &mut World, k: &Rc<Kept>) {
    if w.peek(k.creating) != Some(false) || w.peek(k.record) != Some(None) {
        return;
    }
    let visit = k.visit.get();
    let title = k.find_text.borrow().clone();
    let original_slug = k.find_slug.borrow().clone();
    let head = title.trim().to_string();
    if head.is_empty() {
        return say(w, k, "Type the new Command's title first");
    }
    let (slug, script) = (
        k.find_slug.borrow().trim().to_string(),
        k.find_script.borrow().to_string(),
    );
    let id = w.run(
        Some(k.item),
        None,
        &FilesRun::CommandNew { head: head.into() }.spec(),
    );
    w.set(k.creating, true);
    say(w, k, "Creating…");
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if w.rt_ref().signal_alive(k.status.id) {
            w.set(k.creating, false);
            let here = visit == k.visit.get() && w.peek(k.record) == Some(None);
            match state {
                RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<Created>()) {
                    Some(made) => {
                        let record = made.0;
                        for (name, text) in [("slug", &slug), ("body", &script)] {
                            if let (Some(field), false) = (w.schema.id(name), text.is_empty()) {
                                w.mutate(record, field, Value::Text(text.as_str().into()));
                            }
                        }
                        if here
                            && *k.find_text.borrow() == title
                            && *k.find_slug.borrow() == original_slug
                            && &**k.find_script.borrow() == script
                        {
                            *k.find_text.borrow_mut() = Arc::from("");
                            *k.find_slug.borrow_mut() = Arc::from("");
                            *k.find_script.borrow_mut() = Arc::from("");
                            show(w, &k, Some(record));
                        } else if here {
                            say(
                                w,
                                &k,
                                format!(
                                    "Created {}. Your newer draft is still here.",
                                    title.trim()
                                ),
                            );
                        }
                    }
                    None if here => say(w, &k, "The Command was created. Find it by its title."),
                    None => {}
                },
                RunState::Failed(why) if here => say(w, &k, why.clone()),
                RunState::Stopped(_) if here => say(
                    w,
                    &k,
                    "Creation interrupted. Check saved Commands before retrying.",
                ),
                _ => {}
            }
        }
        w.forget_run(id);
    });
}

fn castle(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, record: RecordId) {
    let (head, slug, body) = (
        w.schema.id("head"),
        w.schema.id("slug"),
        w.schema.id("body"),
    );
    let title = look::wrap_row(w, parent);
    if let Some(head) = head {
        let f = w.field(
            title,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(LINE_H))
                .min_w(160.0)
                .pad(6.0),
            look::field_visual(),
            look::text(EDITOR, INK),
            FieldBinding::Cell {
                record,
                field: head,
            },
            false,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some("Command title".into()),
                ..Default::default()
            },
        );
    }
    let k1 = k.clone();
    look::boxed_button(
        w,
        title,
        look::button_layout().h(Sizing::Fixed(LINE_H)),
        "Find Command",
        move |w| show(w, &k1, None),
    );
    let k2 = k.clone();
    let start = look::button(w, title, "Run", move |w| run(w, &k2));
    w.set_layout(start, look::button_layout().h(Sizing::Fixed(LINE_H)));
    let expanded = w.signal(false);
    let item = k.item;
    let editor = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column().scroll_y(),
        Visual::NONE,
    );
    let editor_height = w.memo(move |w| {
        let height = w.item_size(item)[1];
        let limit = if w.get(expanded) { 0.22 } else { 0.67 };
        (height * limit).min((height - 190.).max(64.))
    });
    w.effect(move |w| {
        let mut layout = LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .gap(look::COLUMN_GAP)
            .scroll_y();
        layout.max[1] = w.read(editor_height);
        w.set_layout(editor, layout);
    });
    let source = look::stack(w, editor);
    let settings = look::wrap_row(w, editor);
    let identity = look::form_column(w, settings, 136.);
    look::label(w, identity, NOTE, look::MUTED, "Slug · Enter to save");
    if let Some(slug) = slug {
        let now = match w.store.peek(record, slug) {
            Value::None => Arc::from(""),
            v => v.display(),
        };
        let f = w.field(
            identity,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(LINE_H))
                .pad(6.0),
            look::field_visual(),
            look::text(look::INPUT, INK),
            FieldBinding::Local,
            false,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some("Command slug".into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&f) {
            fs.field.max_chars = 256;
        }
        if !now.is_empty() {
            w.set_field_text(f, &now);
        }
        let k3 = k.clone();
        look::on_submit(w, f, move |w| {
            let text = look::field_text(w, f);
            let id = w.mutate(
                record,
                slug,
                if text.is_empty() {
                    Value::None
                } else {
                    Value::Text(text.into())
                },
            );
            say(w, &k3, "Saving the slug…");
            let k = k3.clone();
            w.on_receipt(id, move |w, r| {
                if w.rt_ref().signal_alive(k.status.id) && w.peek(k.record) == Some(Some(record)) {
                    match r {
                        Ok(()) => say(w, &k, "Slug saved"),
                        Err(why) => say(w, &k, why),
                    }
                }
            });
        });
        w.effect(move |w| {
            let v = match w.cell(record, slug) {
                Value::None => Arc::from(""),
                v => v.display(),
            };
            w.untrack(|w| {
                if w.focus_tracked() != Some(f) && w.field_text(f).is_some_and(|t| t != &*v) {
                    w.set_field_text(f, &v);
                }
            });
        });
    }
    if let Some(body) = body {
        let script = k.clone();
        let raw = move |w: &mut World, parent: NodeIdx| {
            let scroll = w.node(
                parent,
                NodeKind::Scroll,
                LayoutStyle::column().scroll_y(),
                look::field_visual(),
            );
            w.effect(move |w| {
                let toolbar = look::BUTTON_MIN_H + look::COLUMN_GAP;
                let height = (w.read(editor_height) - toolbar).clamp(60.0, SCRIPT_HEIGHT);
                w.set_layout(
                    scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(height))
                        .scroll_y(),
                );
            });
            let style = TextStyle {
                face: w.mono_face,
                size: CODE,
                line_height: look::LINE_HEIGHT,
                colour: INK,
            };
            let f = w.field(
                scroll,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                Visual::NONE,
                style,
                FieldBinding::Cell {
                    record,
                    field: body,
                },
                true,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Command script".into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&f) {
                fs.field.max_chars = MAX_SCRIPT_CHARS;
            }
            script.script_field.set(f);
            let k4 = script.clone();
            w.on_cleanup(move |_w| {
                if k4.script_field.get() == f {
                    k4.script_field.set(NIL);
                }
            });
        };
        if let Some(hook) = w.ext::<lince_component_hosts::CommandSource>() {
            (hook.0)(w, source, record, SCRIPT_HEIGHT, Rc::new(raw));
        } else {
            look::label(w, source, NOTE, INK, "Shell script");
            raw(w, source);
        }
        status_line(w, source, "Script save status", move |w| {
            w.save_status_tracked(record, body).label().into()
        });
    }
    let directory = look::form_column(w, settings, 238.);
    let language = w
        .ext::<Languages>()
        .and_then(|all| all.0.borrow().get(&record).copied());
    let (starting, runs) = (k.starting, k.runs);
    look::bind_action_style(w, start, look::ActionStyle::Primary, move |w| {
        language.is_some_and(|state| !matches!(w.get(state), Ok(Some(_))))
            || w.get(starting)
            || w.with(runs, |runs| runs.iter().any(|r| r.finished_ms.is_none()))
    });
    w.bound_label(
        directory,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(NOTE, look::MUTED),
        move |w| match language.map(|s| w.get(s)) {
            Some(Ok(Some(CommandSettings {
                language: CommandLanguage::Lingua,
                ..
            }))) => "Working directory · unused in Lingua".into(),
            _ => "Bash working directory · ~ is home".into(),
        },
    );
    let initial = k.cwd.borrow().clone();
    let cwd = look::input(
        w,
        directory,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(LINE_H)),
        "Working directory",
        &initial,
        MAX_CWD_BYTES,
    );
    let k5 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(cwd).map(|(t, _)| t).unwrap_or_default();
        if *k5.cwd.borrow() != t {
            *k5.cwd.borrow_mut() = t;
            w.untrack(|w| bump(w, k5.cwd_rev));
        }
    });
    let block = credits::block(w, editor);
    let controls = look::wrap_row(w, block);
    credits::credits(w, block, controls, credits::CREDITS);
    let (k6, k7) = (k.clone(), k.clone());
    look::toggle(
        w,
        controls,
        move |w| {
            if w.get(k6.show_output) {
                "Show output on Run: on".into()
            } else {
                "Show output on Run: off".into()
            }
        },
        move |w| {
            let on = w.peek(k7.show_output).unwrap_or(true);
            w.set(k7.show_output, !on);
        },
    );
    let activity = look::wrap_row(w, parent);
    look::label(w, activity, look::SUBTITLE, INK, "Recent runs");
    look::toggle_button(
        w,
        activity,
        expanded,
        "Run history size",
        "Expand output",
        "Restore editor",
    );
    let k8 = k.clone();
    status_line(w, parent, "Command status", move |w| status(w, &k8));
    let history = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(look::COLUMN_GAP)
            .scroll_y(),
        Visual::NONE,
    );
    look::paragraph(
        w,
        history,
        NOTE,
        look::MUTED,
        "10 finished runs retained · 256 MiB output limit per run",
    );
    let k9 = k.clone();
    let k10 = k.clone();
    look::keyed(
        w,
        history,
        move |w| {
            w.get(k9.runs)
                .iter()
                .map(|r| r.id.clone())
                .collect::<Vec<Arc<str>>>()
        },
        move |w, parent, id| run_entry(w, parent, &k10, id.clone()),
    );
}

fn run_entry(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, id: Arc<str>) -> NodeIdx {
    let entry = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .gap(look::COLUMN_GAP),
        Visual::NONE,
    );
    let head = look::wrap_row(w, entry);
    let (k1, id1) = (k.clone(), id.clone());
    let info = w.memo(move |w| w.get(k1.runs).iter().find(|r| r.id == id1).cloned());
    let (k3, id3) = (k.clone(), id.clone());
    let line = look::bound_button(
        w,
        head,
        "Show or hide this run's output",
        move |w| {
            let run = w.read(info);
            run.map(|r| {
                let offset = w.local_offset_s(r.started_ms.min(i64::MAX as u64) as i64);
                caption(&r, offset)
            })
            .unwrap_or_default()
            .into()
        },
        move |w| {
            let open = w.peek(k3.open).is_some_and(|o| o.contains(&id3));
            set_open(w, &k3, &id3, !open);
        },
    );
    w.set_layout(line, look::button_layout().w(Sizing::Fill(1.0)));
    let stop_host = w.node(head, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let (k4, id4) = (k.clone(), id.clone());
    w.effect(move |w| {
        if w.read(info).is_none_or(|r| r.finished_ms.is_some()) {
            return;
        }
        let (k, id) = (k4.clone(), id4.clone());
        w.untrack(|w| {
            look::button(w, stop_host, look::tr(look::Tr::Stop), move |w| {
                stop(w, &k, &id)
            });
        });
    });
    let content = look::stack(w, entry);
    let (k6, id6) = (k.clone(), id.clone());
    let reading = w.memo(move |w| -> Option<Result<OutputView, Arc<str>>> {
        let _ = w.get(k6.outputs_rev);
        let output = k6.outputs.borrow().get(&id6).copied();
        output
            .and_then(|o| w.run_state(o))
            .and_then(|state| match &state {
                RunState::Failed(why) => Some(Err(why.clone())),
                RunState::Running(p) | RunState::Stopping(p) => p
                    .partial
                    .as_ref()
                    .and_then(|r| r.get::<OutputView>())
                    .cloned()
                    .map(Ok),
                RunState::Done(r) | RunState::Stopped(r) => r
                    .as_ref()
                    .and_then(|r| r.get::<OutputView>())
                    .cloned()
                    .map(Ok),
            })
    });
    let (k5, id5) = (k.clone(), id.clone());
    w.effect(move |w| {
        if !w.get(k5.open).contains(&id5) {
            return;
        }
        let Some(run) = w.untrack(|w| w.read(info)) else {
            return;
        };
        let reading = w.read(reading);
        let (k7, id7) = (k5.clone(), id5.clone());
        w.untrack(|w| {
            look::paragraph(
                w,
                content,
                STATUS,
                INK,
                &format!("Local machine · {}", run.cwd),
            );
            let script = w.node(
                content,
                NodeKind::Scroll,
                LayoutStyle {
                    max: [f32::INFINITY, 140.0],
                    ..LayoutStyle::column().w(Sizing::Fill(1.0)).scroll_y()
                },
                Visual::NONE,
            );
            w.label(
                script,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(NOTE, INK),
                &run.script,
            );
            match reading {
                Some(Ok(view)) => {
                    let panel = w.node(
                        content,
                        NodeKind::Box,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(470.0))
                            .gap(look::COLUMN_GAP),
                        Visual::NONE,
                    );
                    let body = look::frame(w, panel, "Terminal");
                    let actions = look::wrap_row(w, body);
                    let style = TextStyle {
                        face: w.mono_face,
                        size: CODE,
                        line_height: look::LINE_HEIGHT,
                        colour: TERM_FG,
                    };
                    let term = w.terminal(
                        body,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .min_h(72.0)
                            .clip(),
                        Visual {
                            fill: TERM_BG,
                            ..Visual::NONE
                        },
                        view.screen.clone(),
                        style,
                    );
                    w.semantics(
                        term,
                        Semantics {
                            role: Role::Group,
                            name: Some("Run output".into()),
                            ..Default::default()
                        },
                    );
                    let (k8, id8) = (k7.clone(), id7.clone());
                    let note = Rc::new(move |w: &mut World| -> Arc<str> {
                        let _ = w.get(k8.outputs_rev);
                        let output = k8.outputs.borrow().get(&id8).copied();
                        output
                            .and_then(|o| w.run_state(o))
                            .and_then(|state| state.progress().and_then(|p| p.note.clone()))
                            .unwrap_or_else(|| Arc::from(""))
                    });
                    let told: Signal<Option<(Arc<str>, Arc<str>)>> = w.signal(None);
                    look::button(w, actions, "Copy screen", move |w| {
                        let text: Vec<Arc<str>> = (0..u16::MAX)
                            .map_while(|r| w.term_row_text(term, r))
                            .collect();
                        let text = text
                            .iter()
                            .map(|l| l.trim_end())
                            .collect::<Vec<_>>()
                            .join("\n");
                        w.copy_text(text.trim_end());
                    });
                    typing(w, &k7, &id7, term, note.clone(), told);
                    let (k9, id9, note9) = (k7.clone(), id7.clone(), note.clone());
                    look::button(w, actions, "Paste", move |w| {
                        let now = w.untrack(|w| note9(w));
                        paste(w, &k9, &id9, term, now, told);
                    });
                    look::button(w, actions, "Scroll up", move |w| {
                        w.term_scroll_lines(term, -10)
                    });
                    look::button(w, actions, "Scroll down", move |w| {
                        w.term_scroll_lines(term, 10)
                    });
                    let foot = credits::block(w, body);
                    status_line(w, foot, "Run output status", move |w| {
                        let now = note(w);
                        match w.get(told) {
                            Some((over, said)) if over == now => said,
                            _ => now,
                        }
                    });
                    credits::credits(w, foot, actions, credits::CREDITS);
                    let controls = look::wrap_row(w, panel);
                    for (name, ask) in [
                        ("From start", Ask::Start),
                        ("Next output", Ask::Next),
                        ("Follow latest", Ask::Follow),
                    ] {
                        let playback = view.playback.clone();
                        look::button(w, controls, name, move |w| {
                            playback.ask(ask);
                            if ask == Ask::Follow {
                                w.term_follow(term);
                            }
                        });
                    }
                }
                Some(Err(why)) => {
                    look::paragraph(
                        w,
                        content,
                        STATUS,
                        INK,
                        &format!("Output unavailable: {why}"),
                    );
                }
                None => {
                    look::paragraph(w, content, STATUS, INK, crate::runs::OUTPUT_LOADING);
                }
            }
        });
    });
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_typed_into_a_run_send_the_terminals_bytes() {
        assert_eq!(key_input(keysym::RETURN, Mods(0)).as_deref(), Some("\r"));
        assert_eq!(key_input(keysym::UP, Mods(0)).as_deref(), Some("\x1b[A"));
        assert_eq!(
            key_input(keysym::LOWER_C, Mods(Mods::CTRL)).as_deref(),
            Some("\x03")
        );
        assert_eq!(
            key_input(keysym::LOWER_C, Mods(0)),
            None,
            "a letter comes as text"
        );
    }

    fn run(finished: Option<u64>, exit: Option<u32>, error: Option<&str>) -> CommandRunInfo {
        CommandRunInfo {
            id: "run_1".into(),
            script: "ls".into(),
            cwd: "/home".into(),
            started_ms: 1_795_824_000_000,
            finished_ms: finished,
            exit_code: exit,
            error: error.map(Arc::from),
        }
    }

    #[test]
    fn a_runs_line_says_when_how_and_how_long() {
        assert_eq!(
            caption(&run(None, None, None), 0),
            "2026-11-28 00:00:00 · Running"
        );
        assert_eq!(
            caption(&run(Some(1_795_824_001_500), Some(0), None), 0),
            "2026-11-28 00:00:00 · Exit 0 · 1.5s"
        );
        assert_eq!(
            caption(&run(Some(1_795_824_001_500), None, None), 0),
            "2026-11-28 00:00:00 · Exit unknown · 1.5s"
        );
        assert_eq!(
            caption(&run(Some(1_795_824_002_000), None, Some("Stopped")), 0),
            "2026-11-28 00:00:00 · Stopped · 2.0s"
        );
        assert_eq!(
            caption(
                &run(
                    Some(1_795_824_002_000),
                    None,
                    Some("Interrupted when Lince closed")
                ),
                0
            ),
            "2026-11-28 00:00:00 · Interrupted when Lince closed",
            "no duration for an interrupted run"
        );
        assert_eq!(
            time_text(1_795_824_000_000 + 3_723_000, 0),
            "2026-11-28 01:02:03"
        );
    }

    #[test]
    fn a_runs_time_is_local() {
        assert_eq!(
            caption(&run(None, None, None), -10_800),
            "2026-11-27 21:00:00 · Running"
        );
        assert_eq!(
            time_text(1_795_824_000_000 + 20 * 3_600_000, 19_800),
            "2026-11-29 01:30:00"
        );
    }
}

#[cfg(test)]
mod finder_tests {
    use super::*;
    use lince_content::bus::{Body, Envelope, Receipt, Reply, Request};
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::vocab::Lod;

    fn finder(width: f32) -> (StageDouble, Rc<Store>) {
        let mut fonts = lince_content::text::FontDb::default();
        let lato = include_bytes!("../../../institute/assets/fonts/Lato/Lato-Regular.ttf");
        fonts.push(lince_content::text::face_from_bytes(Arc::new(lato.to_vec()), 0).unwrap());
        let (content, block) = headless_content(Arc::new(fonts)).unwrap();
        let mut d = StageDouble::new(content, block, [1280., 900.]);
        let store = Rc::new(Store::default());
        d.w().add_item(
            1,
            "Command",
            command(store.clone(), CommandDef::new(None, 31)),
        );
        d.place(1, [0., 0.], [width, SIZE[1]], Lod::Live);
        d.pump();
        d.attach();
        (d, store)
    }

    fn creates(d: &StageDouble) -> Vec<MutationId> {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Run { id, spec, .. } if spec.contains("command-new") => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn sent(d: &StageDouble) -> Vec<(MutationId, Arc<str>, Arc<str>)> {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|request| {
                let Request::Run { id, spec, .. } = request else {
                    return None;
                };
                match FilesRun::parse(spec)? {
                    Ok(FilesRun::CommandInput { run, text }) => Some((*id, run, text)),
                    _ => None,
                }
            })
            .collect()
    }

    #[test]
    fn enter_waits_for_its_text_and_a_refused_write_discards_the_tail() {
        let (mut d, store) = finder(SIZE[0]);
        let k = store.kept.get(&d.c.w, 1).unwrap();
        show(d.w(), &k, Some(45));
        let told = d.w().signal(None);
        let type_text = |d: &mut StageDouble, run: &str, text: &str| {
            send_input(
                d.w(),
                &k,
                &run.into(),
                text.into(),
                "Following".into(),
                told,
            );
        };
        type_text(&mut d, "one", "o");
        type_text(&mut d, "one", "k");
        type_text(&mut d, "one", "\r");
        type_text(&mut d, "two", "no");
        type_text(&mut d, "two", "\r");
        let writes = sent(&d);
        assert_eq!(writes.len(), 2);
        assert_eq!(&*writes[0].2, "o");
        assert_eq!(&*writes[1].2, "no");
        for (id, result) in [
            (writes[0].0, Ok(None)),
            (writes[1].0, Err("Refused".into())),
        ] {
            d.w().apply_envelope(&Envelope {
                stamp: 1,
                body: Body::Receipt(Receipt::Done { id, result }),
            });
        }
        let writes = sent(&d);
        assert_eq!(writes.len(), 3);
        assert_eq!(&*writes[2].1, "one");
        assert_eq!(&*writes[2].2, "k\r");
        assert_eq!(&*d.w().peek(told).flatten().unwrap().1, "Refused");
        type_text(&mut d, "one", "later");
        show(d.w(), &k, Some(84));
        d.w().apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Done {
                id: writes[2].0,
                result: Ok(None),
            }),
        });
        assert_eq!(sent(&d).len(), 3);
    }

    #[test]
    fn run_waits_for_the_selected_language() {
        let (mut d, store) = finder(SIZE[0]);
        let k = store.kept.get(&d.c.w, 1).unwrap();
        let state = language_settings(d.w(), 45);
        show(d.w(), &k, Some(45));
        d.pump();
        let button = d.find(Role::Button, "Run").unwrap();
        assert!(d.c.w.rows.semantics[&button].disabled);
        d.w().set(
            state,
            Ok(Some(CommandSettings {
                language: CommandLanguage::Bash,
                managed: false,
            })),
        );
        d.pump();
        assert!(!d.c.w.rows.semantics[&button].disabled);
        d.w().set(state, Err("Unavailable".into()));
        d.pump();
        assert!(d.c.w.rows.semantics[&button].disabled);
    }

    #[test]
    fn the_finder_wraps_without_displacing_its_commit() {
        for (width, same_line) in [(320., false), (SIZE[0], true)] {
            let (d, _) = finder(width);
            let title = d
                .node_rect(d.find(Role::TextInput, "Title").unwrap())
                .unwrap();
            let slug = d
                .node_rect(d.find(Role::TextInput, "Slug").unwrap())
                .unwrap();
            assert_eq!((title[1] - slug[1]).abs() < 1., same_line);
            assert!(d.visible(d.find(Role::Button, "Create").unwrap()));
        }
    }

    #[test]
    fn a_delayed_create_leaves_a_later_draft_and_other_records_alone() {
        for navigate in [false, true] {
            let (mut d, store) = finder(SIZE[0]);
            let field = d.find(Role::TextInput, "Title").unwrap();
            d.w().set_field_text(field, "First");
            d.pump();
            let k = store.kept.get(&d.c.w, 1).unwrap();
            create(d.w(), &k);
            create(d.w(), &k);
            d.pump();
            let ids = creates(&d);
            assert_eq!(ids.len(), 1);
            let button = d.find(Role::Button, "Create").unwrap();
            assert!(d.c.w.rows.semantics[&button].disabled);
            d.w().set_field_text(field, "Second");
            d.pump();
            if navigate {
                show(d.w(), &k, Some(45));
            }
            d.w().apply_envelope(&Envelope {
                stamp: 1,
                body: Body::Receipt(Receipt::Done {
                    id: ids[0],
                    result: Ok(Some(Reply::new(Created(87)))),
                }),
            });
            d.pump();
            assert_eq!(d.w().peek(k.record), Some(navigate.then_some(45)));
            assert_eq!(&**k.find_text.borrow(), "Second");
            assert_eq!(d.w().peek(k.creating), Some(false));
            if !navigate {
                assert_eq!(d.w().field_text(field), Some("Second"));
                create(d.w(), &k);
                assert_eq!(creates(&d).len(), 2);
            }
        }
    }
}
