//! F5's editor (P-78): the program of a Record's shader effect in a code editor item, previewed as
//! it is typed and saved into the Record's `lince.wgsl` extension.
//!
//! - **Opened by a named event**, [`EDIT_EFFECT`] carrying the Record (its `RecordId`), from any
//!   component, or by the command `effect.edit` for the selected card: an item of kind [`KIND`] is
//!   placed at the centre of the view, as one user action. It is saved by the Record's uid and
//!   comes back after a restart on the same program.
//! - **What it edits**: one program of the Record's default effect — the one its quantity selects
//!   when the document opens, kept by name from then on. A Record with no effect opens on a
//!   starter program, and its first save makes the effect. One document per Record
//!   (`editor::effect_doc`), shared by every editor of it; the effect's rules, its other programs
//!   and its mode have no editor yet.
//! - **Live preview**: at the end of each Content turn in which the document's text moved
//!   (`World::on_turn_end`; a turn pays one comparison per open document, and nothing runs at
//!   rest) the text goes to the Stage as the candidate of every item that shows that program
//!   (`effects::Installed::preview`): the last working one stays on screen until the new one is
//!   ready (R33), and the check's findings come back for that text and mark the editor's lines
//!   (stage DS-83). When no item shows the program, the same check runs on a Content worker and
//!   reports the same way.
//! - **Saving**: Ctrl+S reaches the Program as the editor's `save-document` event. The text goes
//!   to the adapter as `save-effect` with the revision of the saved text the document stands on;
//!   the adapter stores the extension with that one program replaced (the engine's
//!   `SetExtension`, which checks it as the product does). The heading says "changed" while the
//!   text is not the saved one; a refusal leaves it so and says why on the editor's status line.
//!   A save refused because the saved program changed meanwhile is replaced by saving again.
//! - **A saved program that changes under the editor** (another device, another editor): a
//!   document without changes of its own follows it; one with changes keeps the user's text.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_components::editor::{self, DocStore, EditorDef, SaveDocument, Syntax};
use lince_content::bus::RecordId;
use lince_content::jobs::JobId;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, ShellEvent, World};
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_wire::source_revision;

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::effects::{self, Edited, Held};
use crate::saving::Settings;

/// The saved scene's kind of an effect editor's item (`Content::Native`).
pub const KIND: &str = "effect-editor";
/// The named event that opens one: any component emits it with the Record (`RecordId`).
pub const EDIT_EFFECT: &str = "edit-effect";
/// A new editor's box, logical px.
pub const SIZE: [f32; 2] = [760.0, 600.0];
/// The workspace setting that says the kind's default elements were seeded (it has none).
pub const SEEDED: &str = "effects.seeded";

/// The settings: the Record whose effect it edits — its uid when a result of some run named it,
/// and its id — and the program's name.
const RECORD: &str = "effect.record";
const ID: &str = "effect.id";
const PROGRAM: &str = "effect.program";
/// Another Organ's Record (its card on a Kanban reading that Organ): that Organ, saved with the
/// uid, so a later run opens the editor on that Organ's Record again.
const ORGAN: &str = "effect.organ";

/// The program a Record with no effect starts from, and its name: the product's contract
/// (`shade(uv, inputs)`), so the engine's check takes it, written over a few lines to edit.
pub const NEW_PROGRAM: &str = "main";
pub const STARTER: &str = "// A new effect: the colour of each point of the card.\n// uv runs from (0, 0) at the top left to (1, 1); inputs.time counts seconds.\nfn shade(uv: vec2<f32>, inputs: ShaderInputs) -> vec4<f32> {\n    let wave = 0.5 + 0.5 * sin(uv.x * 6.2832 + inputs.time);\n    return vec4<f32>(uv.x, uv.y * wave, 0.6, 1.0);\n}\n";

/// The editor's text: WGSL takes the Rust-like colours (keywords, comments, numbers).
const SYNTAX: Syntax = Syntax::Rust;
const TEXT_SIZE: f32 = 14.0;
/// The heading and the lines said in place of the editor.
const SMALL: TextStyle = TextStyle {
    face: 0,
    size: 12.0,
    line_height: 1.3,
    colour: lince_controls::look::MUTED,
};

/// Where a document stands against what is saved: the heading's mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The text is the saved program's.
    Saved,
    /// The text is not the saved one.
    Changed,
    /// The Record has no effect yet: the first save makes it.
    New,
}

/// What an editor's item shows in place of the editor until the effect is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The effects query has not answered.
    Waiting,
    /// The Record's extension does not read, or names no program.
    Unreadable,
    /// The document is open: which opening of it (its editors build again for a new one).
    Open(u32),
}

/// A document open on one program of a Record's effect.
struct Open {
    doc: RefCell<Rc<RefCell<editor::Doc>>>,
    /// The program's name among the default effect's programs.
    name: Arc<str>,
    /// The revision of the saved text the document stands on; `None`: the Record has no effect.
    base: Cell<Option<u64>>,
    /// The document's revision last looked at (the turn-end hook).
    seen: Cell<u64>,
    /// Whether the text is not the saved one, and the heading's mark that says so.
    changed: Cell<bool>,
    mark: Signal<Mark>,
    /// A save is under way.
    saving: Cell<bool>,
    /// The next save replaces the saved program whatever it is: the user was told it changed.
    replace: Cell<bool>,
    /// The newest save's refusal, with the document's revision it was refused at: said again if a
    /// check of that same text reports afterwards, so the check's line never hides why the save
    /// failed.
    refused: RefCell<Option<(u64, Arc<str>)>>,
    /// Which opening of the Record's document this is, and the signal that says a new one was
    /// made outside the editors' own computation (their memo reads it).
    generation: Cell<u32>,
    opened: Signal<u32>,
    /// The worker's check under way, when no item shows the text.
    check: Cell<Option<JobId>>,
    /// Owns the signals: disposed when the document closes.
    scope: ScopeId,
}

/// What an item of the kind edits.
struct Shown {
    record: RecordId,
    /// The Record's uid, once known.
    uid: RefCell<Option<Text>>,
    /// The program its saved settings named.
    program: Option<Arc<str>>,
}

/// The effect editors on Content's thread, a World extension.
pub struct Editors {
    docs: Rc<DocStore>,
    /// The adapter's uid ↔ id map.
    uids: Arc<Mutex<Interner>>,
    open: RefCell<HashMap<RecordId, Rc<Open>>>,
    items: RefCell<HashMap<ItemId, Shown>>,
    generations: Cell<u32>,
    /// The Records whose effect's check reported in this turn.
    checked: RefCell<Vec<RecordId>>,
}

impl std::fmt::Debug for Editors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Editors")
            .field("open", &self.open.borrow().len())
            .field("items", &self.items.borrow().len())
            .finish_non_exhaustive()
    }
}

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

/// The store does not offer the kind: an editor is always of a Record.
pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Text> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(t)
            } else {
                None
            }
        })
        .filter(|t| !t.is_empty())
}

fn lock(uids: &Mutex<Interner>) -> std::sync::MutexGuard<'_, Interner> {
    uids.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The Record of saved `settings`, as this run's id: its uid interned when saved (the adapter can
/// then name it from the first request), scoped to its Organ for another Organ's Record, else its
/// id.
fn record_of(
    uids: &Mutex<Interner>,
    settings: &[(Text, Value)],
) -> Option<(RecordId, Option<Text>)> {
    match (text(settings, RECORD), text(settings, ORGAN)) {
        (Some(uid), Some(organ)) => Some((
            lock(uids).scoped_id(&Arc::from(format!("organ/{organ}")), uid),
            Some(uid.clone()),
        )),
        (Some(uid), None) => Some((lock(uids).id(uid), Some(uid.clone()))),
        (None, _) => settings
            .iter()
            .find(|(k, _)| &**k == ID)
            .and_then(|(_, v)| {
                if let Value::Int(i) = v {
                    Some((*i as u64, None))
                } else {
                    None
                }
            }),
    }
}

/// The Organ of `record` when it is another Organ's (the adapter's map scopes it to "organ/…").
fn organ_of(uids: &Mutex<Interner>, record: RecordId) -> Option<Text> {
    lock(uids)
        .source(record)
        .and_then(|s| s.strip_prefix("organ/"))
        .map(Text::from)
}

/// The settings to save of an editor of `record` (keys in a fixed order).
fn settings_of(
    record: RecordId,
    uid: Option<&Text>,
    program: Option<&str>,
    organ: Option<&Text>,
) -> Settings {
    let mut s = vec![(Text::from(ID), Value::Int(record as i64))];
    if let Some(uid) = uid {
        s.push((Text::from(RECORD), Value::Text(uid.clone())));
        if let Some(organ) = organ {
            s.push((Text::from(ORGAN), Value::Text(organ.clone())));
        }
    }
    if let Some(program) = program {
        s.push((Text::from(PROGRAM), Value::Text(Text::from(program))));
    }
    s
}

/// The Record a document key names, if it is an effect's source (`editor::effect_doc`).
fn effect_of(key: &str) -> Option<RecordId> {
    key.strip_prefix("effect:").and_then(|s| s.parse().ok())
}

/// The heading: whose effect, which program, and whether the text is the saved one.
fn heading(title: &str, program: &str, mark: Mark) -> String {
    let whose = if title.is_empty() {
        "Effect".to_string()
    } else {
        format!("Effect of '{title}'")
    };
    let state = match mark {
        Mark::Saved => "",
        Mark::Changed => " · changed, Ctrl+S saves",
        Mark::New => " · not saved yet, Ctrl+S saves",
    };
    format!("{whose} · program '{program}'{state}")
}

/// Installs the effect editors in Content: `docs` is the components' document store, `uids` the
/// adapter's map. Hears [`EDIT_EFFECT`] and the editors' `save-document`, and previews each
/// document whose text moved at the end of the turn. After `effects::install`.
pub fn install(w: &mut World, docs: Rc<DocStore>, uids: Arc<Mutex<Interner>>) -> Rc<Editors> {
    let ed = Rc::new(Editors {
        docs,
        uids,
        open: RefCell::default(),
        items: RefCell::default(),
        generations: Cell::new(0),
        checked: RefCell::default(),
    });
    w.set_ext(ed.clone());
    let root = w.rt.root();
    let (open, save) = (
        w.rt.event_name(EDIT_EFFECT),
        w.rt.event_name(editor::SAVE_DOCUMENT),
    );
    let (saver, heard) = (ed.clone(), ed.clone());
    w.within(root, |w| {
        w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
            if let ShellEvent::EffectChecked { effect, .. } = ev {
                heard.checked.borrow_mut().push(*effect);
            }
        }));
        w.listen(open, |w, msg| {
            if let Some(record) = msg.payload.downcast_ref::<RecordId>() {
                add(w, *record);
            }
        });
        w.listen(save, move |w, msg| {
            if let Some(s) = msg.payload.downcast_ref::<SaveDocument>()
                && let Some(record) = effect_of(&s.key)
            {
                saver.save(w, record, s.text.clone());
            }
        });
    });
    let hook = ed.clone();
    w.on_turn_end(Rc::new(move |w: &mut World| {
        if hook.open.borrow().is_empty() {
            hook.checked.borrow_mut().clear();
            return;
        }
        let moved: Vec<(RecordId, Rc<Open>)> = hook
            .open
            .borrow()
            .iter()
            .filter(|(_, o)| o.doc.borrow().borrow().revision != o.seen.get())
            .map(|(r, o)| (*r, o.clone()))
            .collect();
        for (record, open) in moved {
            hook.text_moved(w, record, &open);
        }
        let checked = std::mem::take(&mut *hook.checked.borrow_mut());
        for record in checked {
            let Some(open) = hook.open.borrow().get(&record).cloned() else {
                continue;
            };
            let refused = open
                .refused
                .borrow()
                .clone()
                .filter(|(at, _)| *at == open.doc.borrow().borrow().revision);
            if let Some((_, why)) = refused {
                editor::saved(w, &hook.docs, &editor::effect_doc(record), Err(why));
            }
        }
    }));
    ed
}

/// Adds an effect editor for `record` at the centre of the view, as one user action.
pub fn add(w: &mut World, record: RecordId) {
    let Some(ed) = w.ext::<Editors>() else { return };
    let uid = lock(&ed.uids).uid(record).cloned();
    let name = w.untrack(|w| w.cell(record, crate::fields::HEAD).display());
    let title = if name.is_empty() {
        "Effect".to_string()
    } else {
        format!("Effect of {name}")
    };
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(KIND),
        },
        [0.0, 0.0],
        SIZE,
        &title,
    );
    let organ = organ_of(&ed.uids, record);
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings: settings_of(record, uid.as_ref(), None, organ.as_ref()),
        }],
    );
}

/// Declares item `item` of the kind, the placement `pid` with `settings`: its builder, its
/// settings watched for saving; false for another kind, before the editors are installed, or when
/// the settings name no Record.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let Some(ed) = w.ext::<Editors>() else {
        return false;
    };
    let Some((record, uid)) = record_of(&ed.uids, settings) else {
        return false;
    };
    let program = text(settings, PROGRAM).map(|p| Arc::<str>::from(&**p));
    ed.items.borrow_mut().insert(
        item,
        Shown {
            record,
            uid: RefCell::new(uid),
            program,
        },
    );
    let reader = ed.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_: &mut World, item| reader.settings(item)),
    );
    w.add_item(item, title, builder(record));
    true
}

/// Items removed: an editor goes, and with the last editor of a Record its document — what
/// shows the Record's effect shows what is saved again.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(ed) = w.ext::<Editors>() else { return };
    for item in items {
        let Some(shown) = ed.items.borrow_mut().remove(item) else {
            continue;
        };
        if ed.items.borrow().values().any(|s| s.record == shown.record) {
            continue;
        }
        let closed = ed.open.borrow_mut().remove(&shown.record);
        if let Some(open) = closed {
            if let Some(job) = open.check.take() {
                w.cancel_job(job);
            }
            ed.docs.close(&editor::effect_doc(shown.record));
            if let Some(fx) = w.ext::<effects::Installed>() {
                fx.preview(w, shown.record, None);
            }
            w.dispose(open.scope);
        }
    }
}

/// The builder of an editor of `record`: a line until the effect is known, then the heading and
/// the code editor of the Record's document.
fn builder(record: RecordId) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let Some(ed) = w.ext::<Editors>() else { return };
        let fill = || {
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
        };
        let col = w.node(root, NodeKind::Box, fill(), Visual::NONE);
        let syncing = ed.clone();
        let phase = w.memo(move |w| syncing.sync(w, item, record));
        w.effect(move |w| {
            let open = match w.read(phase) {
                Phase::Waiting => {
                    w.label(
                        col,
                        LayoutStyle::default().pad(8.0),
                        SMALL,
                        "Loading the effect…",
                    );
                    return;
                }
                Phase::Unreadable => {
                    w.label(
                        col,
                        LayoutStyle::default().pad(8.0),
                        SMALL,
                        "This Record's effect does not read here, so its program cannot be edited.",
                    );
                    return;
                }
                Phase::Open(_) => ed.open.borrow().get(&record).cloned(),
            };
            let Some(open) = open else { return };
            let named = open.clone();
            let head = w.bound_label(col, LayoutStyle::default().pad(4.0), SMALL, move |w| {
                let title = w.cell(record, crate::fields::HEAD).display();
                Arc::from(heading(&title, &named.name, w.get(named.mark)))
            });
            w.semantics(
                head,
                Semantics {
                    role: Role::Label,
                    name: Some("effect".into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
            let body = w.node(col, NodeKind::Box, fill(), Visual::NONE);
            let def = EditorDef {
                doc: editor::effect_doc(record),
                text: Arc::from(""),
                syntax: SYNTAX,
                tab: 4,
                face: w.mono_face,
                size: TEXT_SIZE,
            };
            let build = editor::editor_in(def, ed.docs.clone());
            w.untrack(|w| build(w, item, body));
        });
    })
}

/// The World's check of `text` on a worker, reported as the Stage reports its own (stage DS-83):
/// for a text no item shows, so that its editor still marks what the check finds.
fn check_on_a_worker(w: &mut World, record: RecordId, text: Arc<str>) -> JobId {
    let revision = source_revision(&text);
    w.job(
        move || {
            let program = effects::program(&text, effects::Inputs::default());
            match lince_world::effect::check(&program, lince_world::effect::EffectMode::Flat) {
                Ok(_) => Vec::new(),
                Err(found) => found
                    .into_iter()
                    .map(|d| lince_wire::EffectDiagnostic {
                        line: d.line,
                        column: d.column,
                        message: d.message.into_boxed_str(),
                    })
                    .collect(),
            }
        },
        move |w: &mut World, diagnostics: Vec<lince_wire::EffectDiagnostic>| {
            w.shell_event(&ShellEvent::EffectChecked {
                effect: record,
                revision,
                diagnostics,
            })
        },
    )
}

impl Editors {
    /// What editor `item` saves: its Record (by uid once some result named it) and the program
    /// its document is open on.
    fn settings(&self, item: ItemId) -> Settings {
        let items = self.items.borrow();
        let Some(shown) = items.get(&item) else {
            return Vec::new();
        };
        if shown.uid.borrow().is_none() {
            *shown.uid.borrow_mut() = lock(&self.uids).uid(shown.record).cloned();
        }
        let open = self
            .open
            .borrow()
            .get(&shown.record)
            .map(|o| o.name.clone());
        settings_of(
            shown.record,
            shown.uid.borrow().as_ref(),
            open.as_deref().or(shown.program.as_deref()),
            organ_of(&self.uids, shown.record).as_ref(),
        )
    }

    /// The mark of a document that `changed` against what is saved.
    fn set_changed(&self, w: &mut World, open: &Open, changed: bool) {
        open.changed.set(changed);
        let mark = match (changed, open.base.get()) {
            (false, _) => Mark::Saved,
            (true, Some(_)) => Mark::Changed,
            (true, None) => Mark::New,
        };
        if w.peek(open.mark) != Some(mark) {
            w.set(open.mark, mark);
        }
    }

    /// The definition a Record's document opens from.
    fn def(w: &World, record: RecordId, text: &Arc<str>) -> EditorDef {
        EditorDef {
            doc: editor::effect_doc(record),
            text: text.clone(),
            syntax: SYNTAX,
            tab: 4,
            face: w.mono_face,
            size: TEXT_SIZE,
        }
    }

    /// Which document editor `item` of `record` shows, opening it once the effects query has
    /// answered: on the program the item's settings name, else the one the Record's quantity
    /// selects; on the starter for a Record with no effect. Tracked: the query's answer and the
    /// Record's extension and quantity, so an unchanged document follows a saved program that
    /// changes.
    fn sync(&self, w: &mut World, item: ItemId, record: RecordId) -> Phase {
        let Some(fx) = w.ext::<effects::Installed>() else {
            return Phase::Waiting;
        };
        let held = crate::canvas_host::kanban::remote_effect(w, record, Some(item))
            .unwrap_or_else(|| fx.held(w, record));
        let existing = self.open.borrow().get(&record).cloned();
        if let Some(open) = existing {
            self.follow(w, record, &open, &held);
            let _ = w.get(open.opened);
            return Phase::Open(open.generation.get());
        }
        let wanted = self
            .items
            .borrow()
            .get(&item)
            .and_then(|s| s.program.clone());
        let (name, text, base) = match held {
            Held::Waiting => return Phase::Waiting,
            Held::Absent => (Arc::from(NEW_PROGRAM), Arc::from(STARTER), None),
            Held::Effect {
                extension,
                quantity,
            } => match effects::program_text(&extension, quantity.as_deref(), wanted.as_deref()) {
                Some((name, text)) => {
                    let base = Some(source_revision(&text));
                    (name, text, base)
                }
                None => return Phase::Unreadable,
            },
        };
        self.docs.close(&editor::effect_doc(record));
        let doc = self.docs.open(&Self::def(w, record, &text));
        let generation = self.generations.get() + 1;
        self.generations.set(generation);
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let (mark, opened) = w.within(scope, |w| {
            (
                w.signal(if base.is_some() {
                    Mark::Saved
                } else {
                    Mark::New
                }),
                w.signal(generation),
            )
        });
        let seen = doc.borrow().revision;
        let open = Rc::new(Open {
            doc: RefCell::new(doc),
            name: name.clone(),
            base: Cell::new(base),
            seen: Cell::new(seen),
            changed: Cell::new(base.is_none()),
            mark,
            saving: Cell::new(false),
            replace: Cell::new(false),
            refused: RefCell::new(None),
            generation: Cell::new(generation),
            opened,
            check: Cell::new(None),
            scope,
        });
        self.open.borrow_mut().insert(record, open);
        fx.preview(w, record, Some(Edited { name, text }));
        Phase::Open(generation)
    }

    /// The saved program moved under an open document (`held`: what the effects query holds now):
    /// a document without changes of its own is opened anew on it; one with changes, or being
    /// saved, keeps its text, and its next save says the saved program changed.
    fn follow(&self, w: &mut World, record: RecordId, open: &Open, held: &Held) {
        if open.changed.get() || open.saving.get() {
            return;
        }
        let Held::Effect {
            extension,
            quantity,
        } = held
        else {
            return;
        };
        let Some((name, text)) =
            effects::program_text(extension, quantity.as_deref(), Some(&open.name))
        else {
            return;
        };
        if name != open.name || open.base.get() == Some(source_revision(&text)) {
            return;
        }
        self.docs.close(&editor::effect_doc(record));
        let doc = self.docs.open(&Self::def(w, record, &text));
        open.seen.set(doc.borrow().revision);
        *open.doc.borrow_mut() = doc;
        open.base.set(Some(source_revision(&text)));
        let generation = self.generations.get() + 1;
        self.generations.set(generation);
        open.generation.set(generation);
        w.set(open.opened, generation);
        if let Some(fx) = w.ext::<effects::Installed>() {
            fx.preview(w, record, Some(Edited { name, text }));
        }
    }

    /// The document's text moved (seen at the turn's end): its mark, and the live preview — the
    /// text as the candidate of every item that shows the program, checked by the Stage, or by
    /// a worker when no item shows it.
    fn text_moved(&self, w: &mut World, record: RecordId, open: &Open) {
        let (text, revision): (Arc<str>, u64) = {
            let doc = open.doc.borrow();
            let d = doc.borrow();
            (Arc::from(d.text()), d.revision)
        };
        open.seen.set(revision);
        *open.refused.borrow_mut() = None;
        let changed = open.base.get() != Some(source_revision(&text));
        self.set_changed(w, open, changed);
        let Some(fx) = w.ext::<effects::Installed>() else {
            return;
        };
        let shown = fx.preview(
            w,
            record,
            Some(Edited {
                name: open.name.clone(),
                text: text.clone(),
            }),
        );
        if let Some(job) = open.check.take() {
            w.cancel_job(job);
        }
        if !shown {
            open.check.set(Some(check_on_a_worker(w, record, text)));
        }
        if !changed {
            let held = w.untrack(|w| {
                crate::canvas_host::kanban::remote_effect(w, record, None)
                    .unwrap_or_else(|| fx.held(w, record))
            });
            self.follow(w, record, open, &held);
        }
    }

    /// Ctrl+S in an editor of `record`'s document: `text` goes to the adapter with the revision
    /// of the saved text it stands on; the receipt shows on the editor's status line.
    fn save(self: &Rc<Self>, w: &mut World, record: RecordId, text: Arc<str>) {
        let Some(open) = self.open.borrow().get(&record).cloned() else {
            return;
        };
        if open.saving.get() {
            return;
        }
        let key = editor::effect_doc(record);
        let revision = source_revision(&text);
        if open.base.get() == Some(revision) && !open.replace.get() {
            editor::saved(w, &self.docs, &key, Ok(()));
            return;
        }
        let action = crate::adapter::effects::Save {
            effect: None,
            program: open.name.to_string(),
            text: text.to_string(),
            base: open.base.get(),
            replace: open.replace.get(),
        }
        .action();
        let id = w.action(Some(record), &action);
        open.saving.set(true);
        editor::set_status(w, &self.docs, &key, Some(Arc::from("Saving…")));
        let me = self.clone();
        w.on_receipt(id, move |w: &mut World, result: Result<(), Arc<str>>| {
            me.receipt(w, record, revision, result)
        });
    }

    /// The receipt of a save of the text at `revision`: saved, the document stands on that text
    /// (and is changed only by what was typed since); refused, it stays changed and the status
    /// line says why — and a save refused because the saved program changed replaces it next time.
    fn receipt(
        &self,
        w: &mut World,
        record: RecordId,
        revision: u64,
        result: Result<(), Arc<str>>,
    ) {
        let Some(open) = self.open.borrow().get(&record).cloned() else {
            return;
        };
        open.saving.set(false);
        match &result {
            Ok(()) => {
                open.base.set(Some(revision));
                open.replace.set(false);
                *open.refused.borrow_mut() = None;
                let now = source_revision(&open.doc.borrow().borrow().text());
                self.set_changed(w, &open, now != revision);
                crate::canvas_host::kanban::remote_effect_saved(w, record);
            }
            Err(why) => {
                open.replace.set(&**why == crate::adapter::effects::CHANGED);
                *open.refused.borrow_mut() =
                    Some((open.doc.borrow().borrow().revision, why.clone()));
                self.set_changed(w, &open, true);
            }
        }
        editor::saved(w, &self.docs, &editor::effect_doc(record), result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_comes_back_by_its_records_uid_on_the_same_program() {
        let uids = Mutex::new(Interner::default());
        let id = lock(&uids).id("r_A");
        let saved = settings_of(id, Some(&Text::from("r_A")), Some("high"), None);
        assert_eq!(
            saved,
            [
                (Text::from(ID), Value::Int(id as i64)),
                (Text::from(RECORD), Value::Text(Text::from("r_A"))),
                (Text::from(PROGRAM), Value::Text(Text::from("high")))
            ]
        );
        let later = Mutex::new(Interner::default());
        assert_eq!(lock(&later).uid(id), None);
        assert_eq!(
            record_of(&later, &saved),
            Some((id, Some(Text::from("r_A"))))
        );
        assert_eq!(
            lock(&later).uid(id).map(|u| &**u),
            Some("r_A"),
            "the adapter can now name the Record of a save"
        );
        assert_eq!(text(&saved, PROGRAM).map(|p| &**p), Some("high"));
        assert_eq!(
            record_of(&later, &settings_of(7, None, None, None)),
            Some((7, None))
        );
        assert_eq!(record_of(&later, &[]), None, "no Record, no editor");
        assert!(is_kind(KIND) && !is_kind("editor") && !is_default(KIND));
    }

    #[test]
    fn an_editor_of_another_organs_record_comes_back_on_that_organs_record() {
        let uids = Mutex::new(Interner::default());
        let id = lock(&uids).scoped_id(&Arc::from("organ/organ-b"), "r_A");
        let organ = organ_of(&uids, id);
        assert_eq!(organ.as_deref(), Some("organ-b"));
        let saved = settings_of(id, Some(&Text::from("r_A")), None, organ.as_ref());
        assert_eq!(text(&saved, ORGAN).map(|o| &**o), Some("organ-b"));
        let later = Mutex::new(Interner::default());
        let (record, uid) = record_of(&later, &saved).expect("its Record");
        assert_eq!(uid.as_deref(), Some("r_A"));
        assert_eq!(
            lock(&later).source(record).map(|s| &**s),
            Some("organ/organ-b"),
            "that Organ's Record"
        );
        let local = lock(&later).id("r_A");
        assert_ne!(record, local, "not this Cell's");
        assert_eq!(
            organ_of(&later, local),
            None,
            "a Record of this Cell has no Organ"
        );
    }

    #[test]
    fn the_heading_says_what_is_edited_and_where_it_stands() {
        assert_eq!(
            heading("Kanban", "high", Mark::Saved),
            "Effect of 'Kanban' · program 'high'"
        );
        assert_eq!(
            heading("", "main", Mark::New),
            "Effect · program 'main' · not saved yet, Ctrl+S saves"
        );
        assert_eq!(
            heading("Kanban", "low", Mark::Changed),
            "Effect of 'Kanban' · program 'low' · changed, Ctrl+S saves"
        );
        assert_eq!(effect_of(&editor::effect_doc(42)), Some(42));
        assert_eq!(effect_of("file:abc"), None);
    }

    /// The editor on the stage double with the effects installed (P-78): it opens on the program
    /// the Record's quantity selects once the effects query answers; typing shows on the card as
    /// the program's candidate with the report that names the typed text; Ctrl+S sends
    /// `save-effect` standing on the saved text; a refusal leaves the document changed with its
    /// reason, and one for a saved program that changed is replaced by saving again; a save that
    /// goes through leaves it unchanged; and removing the editor shows what is saved again.
    #[test]
    fn an_editor_previews_as_it_is_typed_and_a_refused_save_stays_changed() {
        use lince_content::bus::{
            Body, Envelope, FieldCatalogue, MutationOk, Receipt, Request, Row, Snapshot, Value as V,
        };
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::text::keys::keysym;
        use lince_content::vocab::Lod;
        use lince_wire::Mods;
        let low = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        let high = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        let extension = serde_json::json!({
            "revision": 1,
            "default_effect": "main",
            "effects": { "main": { "label": "Main", "effect": {
                "version": 1, "mode": { "kind": "surface" }, "programs": { "low": low, "high": high },
                "rules": [ { "operator": "less", "value": "0", "program": "low" } ],
                "fallback": "high"
            } } }
        })
        .to_string();
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [1600.0, 800.0]);
        let catalogue: Vec<(&str, u32)> = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect();
        d.w().schema = FieldCatalogue::new(&catalogue);
        let sent: Rc<RefCell<Vec<effects::Change>>> = Rc::default();
        let to_stage = sent.clone();
        effects::install(d.w(), Rc::new(move |c| to_stage.borrow_mut().extend(c)));
        let components = lince_components::Components::install(d.w());
        let uids = Arc::new(Mutex::new(Interner::default()));
        let ed = install(d.w(), components.docs.clone(), uids);
        d.w().add_item(1, "Card", Rc::new(|_: &mut World, _, _| {}));
        d.w().items.get_mut(&1).expect("the card").record = Some(7);
        d.place(1, [800.0, 0.0], [320.0, 96.0], Lod::Live);
        assert!(declare(
            d.w(),
            2,
            KIND,
            "Effect",
            &settings_of(7, None, None, None),
            Pid(9),
            0
        ));
        d.place(2, [0.0, 0.0], SIZE, Lod::Live);
        d.pump();
        assert!(
            ed.open.borrow().is_empty(),
            "nothing opens before the effects query answers"
        );
        let sub = *d
            .w()
            .store
            .subs
            .iter()
            .find(|(_, s)| *s.query == *crate::adapter::effects::query())
            .expect("the effects query")
            .0;
        let (ext, qty) = (
            crate::fields::id("extension").expect("extension"),
            crate::fields::QUANTITY,
        );
        let row = Row {
            key: 7,
            record: 7,
            rev: 1,
            values: smallvec::smallvec![(qty, V::Float(-3.0)), (ext, V::Text(extension.into()))],
        };
        d.c.bus.push_back(Envelope {
            stamp: 1,
            body: Body::Snapshot(Box::new(Snapshot {
                sub,
                rev: 1,
                total: 1,
                keys: Arc::from(vec![7u64]),
                window: 0..1,
                rows: Arc::from(vec![row]),
            })),
        });
        d.pump();
        d.pump();
        let open = ed
            .open
            .borrow()
            .get(&7)
            .cloned()
            .expect("the document opened");
        assert_eq!(&*open.name, "low", "the program a quantity of −3 selects");
        assert_eq!(d.w().peek(open.mark), Some(Mark::Saved));
        assert_eq!(
            components
                .docs
                .doc(&editor::effect_doc(7))
                .expect("in the components' store")
                .borrow()
                .text(),
            low
        );
        assert_eq!(
            sent.borrow().as_slice(),
            [effects::Change::Show {
                item: 1,
                program: Arc::from(low),
                report: effects::report(7, low),
                mesh: false
            }],
            "the card shows the saved program, once"
        );
        assert_eq!(
            ed.settings(2),
            settings_of(7, None, Some("low"), None),
            "saved on the program it opened"
        );

        let view =
            *d.c.w
                .code_views
                .keys()
                .find(|v| d.c.w.rows.item[**v as usize] == 2)
                .expect("the editor's code view");
        let r = d.node_rect(view).expect("its box");
        assert!(
            d.click_at([r[0] + 6.0, r[1] + 12.0]),
            "a press in the first line"
        );
        d.type_keys("// ");
        d.pump();
        let typed = open.doc.borrow().borrow().text();
        assert_ne!(typed, low);
        assert!(typed.contains("// "), "{typed}");
        assert_eq!(
            sent.borrow().last(),
            Some(&effects::Change::Show {
                item: 1,
                program: Arc::from(typed.as_str()),
                report: effects::report(7, &typed),
                mesh: false
            })
        );
        assert_eq!(d.w().peek(open.mark), Some(Mark::Changed));

        let saves = |d: &StageDouble| -> Vec<(u64, serde_json::Value)> {
            d.c.w
                .store
                .out
                .iter()
                .filter_map(|r| match r {
                    Request::Action {
                        id,
                        record: Some(7),
                        action,
                    } => Some((*id, serde_json::from_str(action).expect("json"))),
                    _ => None,
                })
                .collect()
        };
        d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
        let first = saves(&d);
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].1,
            serde_json::json!({ "action": "save-effect", "effect": null, "program": "low", "text": typed, "base": source_revision(low), "replace": false })
        );
        let receipt = |d: &mut StageDouble, id: u64, result: Result<MutationOk, Arc<str>>| {
            d.c.bus.push_back(Envelope {
                stamp: 2,
                body: Body::Receipt(Receipt::Mutation { id, result }),
            });
            d.pump();
        };
        receipt(
            &mut d,
            first[0].0,
            Err(Arc::from("Main: low: unknown identifier")),
        );
        assert_eq!(
            d.w().peek(open.mark),
            Some(Mark::Changed),
            "a refusal keeps it marked"
        );
        assert!(!open.replace.get() && !open.saving.get());
        d.attach();
        d.pump();
        let status = |d: &StageDouble| -> String {
            let line = d
                .find(lince_content::rows::Role::Label, "file status")
                .expect("the editor's status line");
            d.c.w
                .rows
                .text
                .get(&line)
                .map(|t| t.text.to_string())
                .unwrap_or_default()
        };
        assert_eq!(status(&d), "Not saved: Main: low: unknown identifier");
        d.send(lince_wire::UiEvent::EffectChecked {
            effect: 7,
            revision: source_revision(&typed),
            diagnostics: Vec::new(),
        });
        d.pump();
        assert_eq!(
            status(&d),
            "Not saved: Main: low: unknown identifier",
            "the check's empty line does not hide the refusal"
        );
        d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
        let second = saves(&d);
        assert_eq!(second.len(), 2);
        receipt(
            &mut d,
            second[1].0,
            Err(Arc::from(crate::adapter::effects::CHANGED)),
        );
        assert_eq!(d.w().peek(open.mark), Some(Mark::Changed));
        d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
        let third = saves(&d);
        assert_eq!(third.len(), 3);
        assert_eq!(
            third[2].1["replace"],
            serde_json::json!(true),
            "the user was told, and saved again"
        );
        receipt(
            &mut d,
            third[2].0,
            Ok(MutationOk {
                record_rev: 0,
                warnings: Vec::new(),
                created: None,
            }),
        );
        assert_eq!(d.w().peek(open.mark), Some(Mark::Saved));
        assert_eq!(
            open.base.get(),
            Some(source_revision(&typed)),
            "it stands on what was saved"
        );
        d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
        assert_eq!(saves(&d).len(), 3);

        d.w().remove(&[2]);
        forget(d.w(), &[2]);
        d.pump();
        assert!(
            ed.open.borrow().is_empty() && components.docs.doc(&editor::effect_doc(7)).is_none(),
            "the document closed with its last editor"
        );
        assert_eq!(
            sent.borrow().last(),
            Some(&effects::Change::Show {
                item: 1,
                program: Arc::from(low),
                report: effects::report(7, low),
                mesh: false
            })
        );
    }

    /// The starter passes both checks: the product's (what a save is checked by) and, rewritten,
    /// the subset's (what the preview is checked by).
    #[test]
    fn the_starter_program_passes_the_products_check_and_the_subsets() {
        nucleus::shader_effect::compile(STARTER).expect("the product's check");
        let program = effects::program(STARTER, effects::Inputs::new([320.0, 96.0], None));
        if let Err(found) =
            lince_world::effect::check(&program, lince_world::effect::EffectMode::Flat)
        {
            panic!("{found:?}\n{program}");
        }
        let extension = crate::adapter::effects::extension_with(
            None,
            &crate::adapter::effects::Save {
                effect: None,
                program: NEW_PROGRAM.into(),
                text: STARTER.into(),
                base: None,
                replace: false,
            },
        )
        .expect("a first save");
        serde_json::from_value::<nucleus::shader_effect::Extension>(extension)
            .expect("an extension")
            .validate()
            .expect("the engine takes it");
    }
}
