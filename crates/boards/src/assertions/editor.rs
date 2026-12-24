//! The assertion editor (E1–E48): one Record's assertions as chips, and an input that adds what is
//! typed in the assertion syntax. **Saved mode** shows and changes a Record's assertions
//! ([`editor`], or [`hosted`] for a host that has no subscriptions to give); **draft mode** keeps
//! its chips until the host that holds it takes them ([`draft`]: "Find or create a Record", an
//! Area's creation defaults, E4).
//!
//! In saved mode the chips are the rows of the Record's assertion query, read from their cells
//! (resolved names included, so a renamed slug is one patch, E11). Edits are shown at once (`05f`
//! §8): an added assertion is a chip before the backend answers, a removed one leaves at once,
//! changes overlap, and a refusal brings back what it refused with its reason in the notice line
//! (E33, E36, E38, E40 changed). Ctrl+Z undoes the last confirmed add or remove and Ctrl+Shift+Z
//! redoes it, with the keyboard on a chip (E41); a refused undo keeps its step.
//!
//! Completions follow the text and the caret: a query of at most 12 rows for the word at the
//! caret, re-issued as it changes (the older one cancelled); Tab or Enter take the highlighted
//! one, Down and Up move the highlight, Escape hides the list until the text changes (E23–E30).

use super::{
    COMPLETION_FIELDS, COMPLETIONS, Complete, ROW_FIELDS, completion_query, rows_query, syntax,
};
use crate::kit;
use crate::outbox::{Action, Outbox, Outcome};
use lince_content::bus::{FieldId, RecordId, Request, RowKey, SubDemand, SubId};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::Mods;
use lince_content::world::World;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Characters the input holds (E6).
pub const INPUT_MAX: usize = 65_536;
/// Chips a draft holds (E39).
pub const MAX_DRAFT: usize = 40;
/// The operation the tutorial sees when an assertion is added (E48).
pub const OP_ASSERT: &str = "apply an assertion";
pub const COMPOSING: &str = "Finish editing assertions before creating the Record";

/// The settings of an assertion editor in saved mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorDef {
    /// The Record whose assertions it shows and changes.
    pub record: RecordId,
    /// The subscription of its assertion rows.
    pub sub: SubId,
    /// The subscription its completions use.
    pub completion: SubId,
    /// Without it, a read-only line per assertion (E3).
    pub editable: bool,
}

/// A chip: a confirmed assertion row, one added and not yet shown, or a draft's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Chip {
    Row(RowKey),
    Pending(u64),
    Draft(u64),
}

/// A confirmed change the editor can undo or redo (E41): an assertion added (and the row that
/// shows it, once known) or removed (and the row that shows it again after an undo).
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Add {
        entry: syntax::Entry,
        row: Option<RecordId>,
    },
    Remove {
        entry: syntax::Entry,
        row: Option<RecordId>,
    },
}

/// Why a change was sent: typed or pressed, or undoing or redoing a step.
#[derive(Clone, Debug, PartialEq)]
enum Tag {
    New,
    Undo(Step),
    Redo(Step),
}

#[derive(Clone, Copy)]
struct Fields {
    predicate: Option<FieldId>,
    predicate_id: Option<FieldId>,
    target: Option<FieldId>,
    address: Option<FieldId>,
    amount: Option<FieldId>,
    unit: Option<FieldId>,
}

#[derive(Clone, Copy)]
struct Fields2 {
    name: Option<FieldId>,
    original: Option<FieldId>,
    concept_id: Option<FieldId>,
    slug: Option<FieldId>,
    head: Option<FieldId>,
}

/// The completion list as it stands: what it completes, the word's byte range in the input.
#[derive(Clone, Debug, PartialEq)]
struct Popup {
    kind: Complete,
    unit: bool,
    start: usize,
    end: usize,
}

/// Saved mode's own state.
struct Saved {
    record: RecordId,
    sub: SubId,
    outbox: Rc<Outbox>,
    /// Assertions added here and not yet shown by the backend: (action, entry, why).
    pending: Signal<Vec<(u64, syntax::Entry, Tag)>>,
    /// Assertions removed here and not yet gone from the rows: (row, action, entry, why).
    hidden: Signal<Vec<(RowKey, u64, syntax::Entry, Tag)>>,
    /// The confirmed rows shown: (row key, the assertion's Record id), without the hidden ones.
    rows: Memo<Vec<(RowKey, RecordId)>>,
    undo: RefCell<Vec<Step>>,
    redo: RefCell<Vec<Step>>,
}

/// Draft mode's own state.
struct DraftSt {
    entries: Signal<Vec<(u64, syntax::Entry)>>,
    next: Cell<u64>,
    disabled: Signal<bool>,
}

enum Src {
    Saved(Saved),
    Draft(DraftSt),
}

struct State {
    src: Src,
    completion: SubId,
    f: Fields,
    names: Fields2,
    notice: Signal<Arc<str>>,
    popup: Signal<Option<Popup>>,
    highlight: Signal<u32>,
    input: Cell<NodeIdx>,
    /// The text at which the list was hidden (Escape, or a suggestion taken): it stays hidden
    /// until the text changes (E30).
    dismissed: RefCell<Option<Arc<str>>>,
    /// The completion query last issued: (kind, text matched).
    asked: RefCell<Option<(Complete, String)>>,
}

impl State {
    fn text(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Option<Arc<str>> {
        f.map(|f| w.cell(r, f).display()).filter(|s| !s.is_empty())
    }

    /// The chip text of a confirmed row (E9, E11).
    fn row_text(&self, w: &mut World, r: RecordId) -> String {
        let pred = self
            .text(w, r, self.f.predicate)
            .or_else(|| self.text(w, r, self.f.predicate_id))
            .unwrap_or_default();
        let (t, a, q, u) = (
            self.text(w, r, self.f.target),
            self.text(w, r, self.f.address),
            self.text(w, r, self.f.amount),
            self.text(w, r, self.f.unit),
        );
        syntax::chip_text(
            &pred,
            t.as_deref(),
            a.as_deref(),
            q.as_deref(),
            u.as_deref(),
        )
    }

    /// The entry a confirmed row stands for, to add it again (an undone removal, E41).
    fn row_entry(&self, w: &World, r: RecordId) -> syntax::Entry {
        let t = |f: Option<FieldId>| {
            f.map(|f| w.store.peek(r, f).display().to_string())
                .filter(|s| !s.is_empty())
        };
        let pinned = t(self.f.predicate_id);
        syntax::Entry {
            concept: t(self.f.predicate)
                .or_else(|| pinned.clone())
                .unwrap_or_default(),
            pinned,
            target: t(self.f.target),
            address: t(self.f.address),
            amount: t(self.f.amount),
            unit: t(self.f.unit),
        }
    }

    /// Whether a confirmed row shows this added entry.
    fn shows(&self, w: &mut World, r: RecordId, e: &syntax::Entry) -> bool {
        let pred = self.text(w, r, self.f.predicate).unwrap_or_default();
        let pid = self.text(w, r, self.f.predicate_id).unwrap_or_default();
        let concept_ok = match &e.pinned {
            Some(p) => &*pid == p.as_str(),
            None => &*pred == e.concept.as_str() || &*pid == e.concept.as_str(),
        };
        concept_ok
            && self.text(w, r, self.f.target).as_deref() == e.target.as_deref()
            && self.text(w, r, self.f.amount).as_deref() == e.amount.as_deref()
    }

    fn saved(&self) -> Option<&Saved> {
        match &self.src {
            Src::Saved(s) => Some(s),
            Src::Draft(_) => None,
        }
    }
}

/// The settings' field ids, by name.
fn fields(w: &World) -> (Fields, Fields2) {
    let id = |n: &str| w.schema.id(n);
    (
        Fields {
            predicate: id("predicate"),
            predicate_id: id("predicate_id"),
            target: id("target"),
            address: id("address"),
            amount: id("amount"),
            unit: id("unit_name"),
        },
        Fields2 {
            name: id("name"),
            original: id("original_name"),
            concept_id: id("concept_id"),
            slug: id("slug"),
            head: id("head"),
        },
    )
}

/// The word at the caret and what it completes (E23, E24): words split at whitespace, `,`, `;`
/// and `:` outside quotes; a word starting with `^`, a digit or `-` gets none. Returns its byte
/// range, the kind, whether it is a unit, and the text to match (without `#`, `@` and quotes,
/// trimmed, lower-cased).
pub fn word_at(text: &str, caret: usize) -> Option<(usize, usize, Complete, bool, String)> {
    let b = text.as_bytes();
    let caret = caret.min(b.len());
    let mut words: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut quoted) = (None::<usize>, false);
    for (i, c) in text.char_indices() {
        let boundary = !quoted && (c.is_whitespace() || matches!(c, ',' | ';' | ':'));
        if c == '"' {
            quoted = !quoted;
        }
        match (boundary, start) {
            (true, Some(s)) => {
                words.push((s, i));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        words.push((s, b.len()));
    }
    let &(s, e) = words.iter().find(|(s, e)| *s <= caret && caret <= *e)?;
    let first = text[s..].chars().next()?;
    if first == '^' || first == '-' || first.is_ascii_digit() {
        return None;
    }
    let typed: String = text[s..caret]
        .trim_start_matches(['#', '@'])
        .replace('"', "")
        .trim()
        .to_lowercase();
    if first != '@' {
        return Some((s, e, Complete::Concepts, false, typed));
    }
    let before = &text[..s];
    let seg = before.rfind([',', ';', '\n']).map_or(0, |i| i + 1);
    let mut unit = false;
    for c in before[seg..].chars().rev() {
        match c {
            ':' => {
                unit = true;
                break;
            }
            '#' => break,
            _ => {}
        }
    }
    Some((
        s,
        e,
        if unit {
            Complete::Concepts
        } else {
            Complete::Records
        },
        unit,
        typed,
    ))
}

/// An assertion editor in saved mode under `parent` (embeddable in a Record's card or form).
pub fn editor(w: &mut World, parent: NodeIdx, def: EditorDef, outbox: Rc<Outbox>) {
    editor_in(w, parent, def, outbox, 4.0);
}

/// [`editor`] with `gap` between its rows (the caption, the box, the suggestions, the notice).
fn editor_in(w: &mut World, parent: NodeIdx, def: EditorDef, outbox: Rc<Outbox>, gap: f32) {
    if !w.store.subs.contains_key(&def.sub) {
        let ids: Vec<FieldId> = ROW_FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
        w.subscribe(
            def.sub,
            rows_query(def.record),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: ids.into(),
                keys_only: false,
            },
        );
    }
    let hidden = w.signal(Vec::<(RowKey, u64, syntax::Entry, Tag)>::new());
    let sub = def.sub;
    let rows = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let h = w.get(hidden);
        let s = w.store.subs.get(&sub);
        keys.into_iter()
            .filter(|k| !h.iter().any(|x| x.0 == *k))
            .map(|k| (k, s.and_then(|s| s.records.get(&k).copied()).unwrap_or(k)))
            .collect::<Vec<_>>()
    });
    let saved = Saved {
        record: def.record,
        sub,
        outbox,
        pending: w.signal(Vec::new()),
        hidden,
        rows,
        undo: RefCell::new(Vec::new()),
        redo: RefCell::new(Vec::new()),
    };
    let st = state(w, Src::Saved(saved), def.completion);
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    );
    kit::label(w, col, kit::SMALL, kit::INK, "Assertions");
    if !def.editable {
        read_only(w, col, &st);
        return;
    }
    body(w, col, &st);
    receipts(w, &st);
}

/// A saved-mode editor of `record` for a host with no subscriptions to give (the Record card,
/// the full Record view): its queries are of Content's own range and end with the host's scope.
pub fn hosted(
    w: &mut World,
    parent: NodeIdx,
    record: RecordId,
    editable: bool,
    outbox: Rc<Outbox>,
) {
    let (sub, completion) = (w.own_sub(), w.own_sub());
    editor_in(
        w,
        parent,
        EditorDef {
            record,
            sub,
            completion,
            editable,
        },
        outbox,
        0.0,
    );
    w.on_cleanup(move |w| {
        for s in [sub, completion] {
            if w.store.subs.remove(&s).is_some() {
                w.store.out.push(Request::Unsubscribe { sub: s });
            }
        }
    });
}

/// An assertion editor in draft mode (E4, E39, E42–E44): what its host reads and sets.
pub struct Draft {
    st: Rc<State>,
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Draft").finish_non_exhaustive()
    }
}

impl Draft {
    fn d(&self) -> &DraftSt {
        match &self.st.src {
            Src::Draft(d) => d,
            Src::Saved(_) => unreachable!("a draft holds draft state"),
        }
    }

    /// The chips and whatever parses in the input, for the host to use (E42): a syntax error
    /// names the problem; while an input method composes, [`COMPOSING`].
    pub fn take(&self, w: &mut World) -> Result<Vec<syntax::Entry>, Arc<str>> {
        let input = self.st.input.get();
        if w.fields.get(&input).is_some_and(|f| f.field.is_composing()) {
            return Err(Arc::from(COMPOSING));
        }
        let mut all: Vec<syntax::Entry> = w
            .peek(self.d().entries)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, e)| e)
            .collect();
        let text = kit::field_text(w, input);
        if !text.is_empty() {
            match syntax::parse(&text) {
                Ok(more) => all.extend(more),
                Err(m) => {
                    w.set(self.st.notice, Arc::from(m));
                    return Err(Arc::from(m));
                }
            }
        }
        Ok(all)
    }

    /// [`Draft::take`] as plain data for a host that cannot name this crate's types: each entry a
    /// JSON object `{"concept","pinned","target","address","amount","unit"}` (strings or null),
    /// the fields of the backend's assertion as `outbox::Action::Assert` carries them.
    pub fn take_json(&self, w: &mut World) -> Result<Vec<String>, Arc<str>> {
        self.take(w).map(|v| v.iter().map(entry_json).collect())
    }

    /// The chips now, tracked: a host narrows what it finds by them (E43).
    pub fn entries(&self, w: &mut World) -> Vec<syntax::Entry> {
        w.get(self.d().entries)
            .into_iter()
            .map(|(_, e)| e)
            .collect()
    }

    /// While the host creates its Record ("Creating…"), the input takes nothing (E44).
    pub fn set_disabled(&self, w: &mut World, on: bool) {
        w.set(self.d().disabled, on);
    }

    /// Empties the chips and the input (the host used them).
    pub fn clear(&self, w: &mut World) {
        w.set(self.d().entries, Vec::new());
        kit::set_field_text(w, self.st.input.get(), "");
        w.set(self.st.notice, Arc::from(""));
    }
}

/// An assertion editor in draft mode under `parent`: its chips stay here until the host takes
/// them ([`Draft::take`]); nothing is sent.
pub fn draft(w: &mut World, parent: NodeIdx) -> Rc<Draft> {
    let completion = w.own_sub();
    let d = DraftSt {
        entries: w.signal(Vec::new()),
        next: Cell::new(1),
        disabled: w.signal(false),
    };
    let st = state(w, Src::Draft(d), completion);
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    kit::label(w, col, kit::SMALL, kit::INK, "Assertions");
    body(w, col, &st);
    w.on_cleanup(move |w| {
        if w.store.subs.remove(&completion).is_some() {
            w.store.out.push(Request::Unsubscribe { sub: completion });
        }
    });
    Rc::new(Draft { st })
}

fn state(w: &mut World, src: Src, completion: SubId) -> Rc<State> {
    let (f, names) = fields(w);
    Rc::new(State {
        src,
        completion,
        f,
        names,
        notice: w.signal(Arc::from("")),
        popup: w.signal(None),
        highlight: w.signal(0),
        input: Cell::new(lince_content::rows::NIL),
        dismissed: RefCell::new(None),
        asked: RefCell::new(None),
    })
}

/// E3: one line per assertion, "#predicate: quantity → object".
fn read_only(w: &mut World, col: NodeIdx, st: &Rc<State>) {
    let s = st.clone();
    kit::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        13.0,
        kit::INK,
        "Assertions",
        move |w| {
            let Some(sv) = s.saved() else {
                return Arc::from("");
            };
            let rows = w.read(sv.rows);
            let lines: Vec<String> = rows
                .into_iter()
                .map(|(_, r)| {
                    let pred = s.text(w, r, s.f.predicate).unwrap_or_default();
                    let mut l = format!("#{pred}");
                    if let Some(q) = s.text(w, r, s.f.amount) {
                        l.push_str(&format!(": {q}"));
                    }
                    if let Some(t) = s
                        .text(w, r, s.f.target)
                        .or_else(|| s.text(w, r, s.f.address))
                    {
                        l.push_str(&format!(" → {t}"));
                    }
                    l
                })
                .collect();
            lines.join("\n").into()
        },
    );
}

/// The chip box, the input, the suggestions and the notice (E5–E8).
fn body(w: &mut World, col: NodeIdx, st: &Rc<State>) {
    let bx = w.node(
        col,
        NodeKind::Box,
        LayoutStyle {
            min: [0.0, 36.0],
            ..LayoutStyle::wrap()
                .w(Sizing::Fill(1.0))
                .pad(4.0)
                .gaps(4.0, 4.0)
                .align(Align::Start, Align::Centre)
        },
        Visual {
            fill: 0,
            border: 1.0,
            border_colour: kit::BORDER,
            radius: 6.0,
            shadow: None,
        },
    );
    let chips = bx;
    let tail = Rc::new(std::cell::Cell::new(None));
    let s = st.clone();
    let s2 = st.clone();
    kit::keyed_before(
        w,
        chips,
        tail.clone(),
        move |w| match &s.src {
            Src::Saved(sv) => {
                let mut v: Vec<Chip> = w
                    .read(sv.rows)
                    .into_iter()
                    .map(|(k, _)| Chip::Row(k))
                    .collect();
                v.extend(
                    w.get(sv.pending)
                        .into_iter()
                        .map(|(id, _, _)| Chip::Pending(id)),
                );
                v
            }
            Src::Draft(d) => w
                .get(d.entries)
                .into_iter()
                .map(|(id, _)| Chip::Draft(id))
                .collect(),
        },
        move |w, parent, chip| chip_rows(w, parent, chip, &s2),
    );
    let input = w.field(
        bx,
        LayoutStyle {
            min: [100.0, 28.0],
            ..LayoutStyle::default().w(Sizing::Fill(1.0)).pad(3.0)
        },
        Visual::NONE,
        kit::text(kit::LEAD, kit::INK),
        lince_content::world::FieldBinding::Local,
        true,
    );
    w.semantics(
        input,
        Semantics {
            role: Role::TextInput,
            name: Some("Assertions".into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&input) {
        fs.field.max_chars = INPUT_MAX;
    }
    st.input.set(input);
    tail.set(Some(input));
    let s = st.clone();
    kit::on_submit(w, input, move |w| add(w, &s));
    let s = st.clone();
    w.rows.handlers.entry(input).or_default().key_mods =
        Some(Rc::new(move |w: &mut World, n, ks, mods, repeat| {
            if completion_key(w, &s, n, ks, mods) {
                return true;
            }
            if ks == keysym::RETURN
                && !mods.has(Mods::SHIFT)
                && !mods.has(Mods::CTRL)
                && !mods.has(Mods::ALT)
            {
                if w.fields.get(&n).is_some_and(|f| f.field.is_composing()) {
                    return false;
                }
                if !repeat {
                    add(w, &s);
                }
                return true;
            }
            false
        }));
    w.rows.handlers.entry(input).or_default().tooltip = Some(Arc::from(
        "Assertions: #planned, #depends-on @project, #cost: 12.5 @unit. Enter adds; Shift+Enter breaks the line; Tab completes.",
    ));
    if let Src::Draft(d) = &st.src {
        let disabled = d.disabled;
        w.effect(move |w| {
            let off = w.get(disabled);
            w.semantics(
                input,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Assertions".into()),
                    disabled: off,
                    ..Default::default()
                },
            );
        });
    }
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, caret)) = w.field_value(input) else {
            return;
        };
        w.untrack(|w| follow(w, &s, &text, caret));
    });
    suggestions(w, col, st);
    let s = st.clone();
    let shown = w.memo(move |w| !w.get(s.notice).is_empty());
    let s = st.clone();
    w.effect(move |w| {
        if !w.read(shown) {
            return;
        }
        let s = s.clone();
        let note = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            kit::text(kit::SMALL, kit::INK),
            move |w| w.get(s.notice),
        );
        w.semantics(
            note,
            Semantics {
                role: Role::Label,
                name: Some("notice".into()),
                ..Default::default()
            },
        );
    });
}

/// One chip (E9, E13, E14), as the product's: its 16 px text and, for a confirmed assertion or a
/// draft's, "×" ("Remove this assertion"), 3 px apart, 5 × 2 px padding. Its 1 px outline with
/// 6 px corners and its "×" show while the pointer is over it or the keyboard is on its "×". Its
/// text follows its cells: a renamed target updates it in place (E11).
fn chip_rows(w: &mut World, parent: NodeIdx, chip: Chip, st: &Rc<State>) -> NodeIdx {
    let rest = Visual {
        fill: 0,
        border: 1.0,
        border_colour: 0,
        radius: 6.0,
        shadow: None,
    };
    let row = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [5.0, 2.0, 5.0, 2.0],
            ..LayoutStyle::row()
                .gap(3.0)
                .align(Align::Start, Align::Centre)
        },
        rest,
    );
    let s = st.clone();
    let t = w.bound_label(
        row,
        LayoutStyle::default(),
        kit::text(kit::LEAD, kit::INK),
        move |w| match (chip, &s.src) {
            (Chip::Row(k), Src::Saved(sv)) => {
                let r = w
                    .store
                    .subs
                    .get(&sv.sub)
                    .and_then(|x| x.records.get(&k).copied())
                    .unwrap_or(k);
                s.row_text(w, r).into()
            }
            (Chip::Pending(id), Src::Saved(sv)) => w
                .get(sv.pending)
                .into_iter()
                .find(|(x, _, _)| *x == id)
                .map_or_else(String::new, |(_, e, _)| entry_chip(&e))
                .into(),
            (Chip::Draft(id), Src::Draft(d)) => w
                .get(d.entries)
                .into_iter()
                .find(|(x, _)| *x == id)
                .map_or_else(String::new, |(_, e)| entry_chip(&e))
                .into(),
            _ => Arc::from(""),
        },
    );
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    if matches!(chip, Chip::Row(_) | Chip::Draft(_)) {
        let (over_chip, over_x) = (w.signal(false), w.signal(false));
        let x = w.node(
            row,
            NodeKind::Box,
            LayoutStyle::default()
                .fixed(20.0, 24.0)
                .align(Align::Centre, Align::Centre),
            Visual::NONE,
        );
        let active =
            w.memo(move |w| w.get(over_chip) || w.get(over_x) || w.focus_tracked() == Some(x));
        w.bound_label(
            x,
            LayoutStyle::default(),
            kit::text(kit::LEAD, kit::INK),
            move |w| Arc::from(if w.read(active) { "×" } else { "" }),
        );
        let s = st.clone();
        lince_controls::look::make_button(w, x, Some("Remove this assertion".into()), move |w| {
            remove(w, &s, chip)
        });
        w.on_hover(row, move |w, _, on| w.set(over_chip, on));
        w.on_hover(x, move |w, _, on| w.set(over_x, on));
        w.effect(move |w| {
            let on = w.read(active);
            w.set_visual(
                row,
                Visual {
                    border_colour: if on { kit::ACCENT } else { 0 },
                    ..rest
                },
            );
        });
        let s = st.clone();
        w.rows.handlers.entry(x).or_default().key_mods =
            Some(Rc::new(move |w: &mut World, _n, ks, mods, _r| {
                undo_key(w, &s, ks, mods)
            }));
    }
    row
}

/// A chip's text before the backend shows it (E14): the concept as typed, or the exact concept
/// ("#c_…") when one was taken from completion.
fn entry_chip(e: &syntax::Entry) -> String {
    let concept = e.pinned.clone().unwrap_or_else(|| e.concept.clone());
    syntax::chip_text(
        &concept,
        e.target.as_deref(),
        e.address.as_deref(),
        e.amount.as_deref(),
        e.unit.as_deref(),
    )
}

/// An entry as a JSON object (a draft's host, [`Draft::take_json`]).
pub fn entry_json(e: &syntax::Entry) -> String {
    let opt = |v: &Option<String>| {
        v.as_deref()
            .map_or(serde_json::Value::Null, serde_json::Value::from)
    };
    serde_json::json!({ "concept": e.concept, "pinned": opt(&e.pinned), "target": opt(&e.target), "address": opt(&e.address), "amount": opt(&e.amount), "unit": opt(&e.unit) }).to_string()
}

fn assert_action(record: RecordId, e: &syntax::Entry) -> Action {
    Action::Assert {
        record,
        concept: e.concept.as_str().into(),
        pinned: e.pinned.as_deref().map(Arc::from),
        target: e.target.as_deref().map(Arc::from),
        address: e.address.as_deref().map(Arc::from),
        amount: e.amount.as_deref().map(Arc::from),
        unit: e.unit.as_deref().map(Arc::from),
    }
}

/// Enter: what was typed is parsed whole; its assertions are chips at once (E31–E33, E39).
fn add(w: &mut World, st: &Rc<State>) {
    let input = st.input.get();
    let text = kit::field_text(w, input);
    if text.is_empty() {
        return;
    }
    let entries = match syntax::parse(&text) {
        Err(m) => {
            w.set(st.notice, Arc::from(m));
            return;
        }
        Ok(e) => e,
    };
    match &st.src {
        Src::Saved(sv) => {
            if !w.operation_allowed(OP_ASSERT) {
                w.set(
                    st.notice,
                    Arc::from("Adding assertions is not available in this step"),
                );
                return;
            }
            let mut p = w.peek(sv.pending).unwrap_or_default();
            for e in entries {
                let id = sv.outbox.send(w, assert_action(sv.record, &e));
                p.push((id, e, Tag::New));
            }
            w.set(sv.pending, p);
            let item = w.rows.item[input as usize];
            w.report_operation(item, OP_ASSERT);
        }
        Src::Draft(d) => {
            if w.peek(d.disabled).unwrap_or(false) {
                return;
            }
            let mut all = w.peek(d.entries).unwrap_or_default();
            if all.len() + entries.len() > MAX_DRAFT {
                w.set(st.notice, Arc::from("Add at most 40 assertions"));
                return;
            }
            for e in entries {
                let id = d.next.get();
                d.next.set(id + 1);
                all.push((id, e));
            }
            w.set(d.entries, all);
        }
    }
    w.set(st.notice, Arc::from(""));
    kit::set_field_text(w, input, "");
}

/// "×": the chip leaves at once (E40 changed); a draft's goes for good.
fn remove(w: &mut World, st: &Rc<State>, chip: Chip) {
    match (&st.src, chip) {
        (Src::Saved(sv), Chip::Row(key)) => {
            let r = w
                .store
                .subs
                .get(&sv.sub)
                .and_then(|s| s.records.get(&key).copied())
                .unwrap_or(key);
            let entry = st.row_entry(w, r);
            let id = sv.outbox.send(
                w,
                Action::Retract {
                    record: sv.record,
                    assertion: r,
                },
            );
            let mut h = w.peek(sv.hidden).unwrap_or_default();
            h.push((key, id, entry, Tag::New));
            w.set(sv.hidden, h);
        }
        (Src::Draft(d), Chip::Draft(id)) => {
            if w.peek(d.disabled).unwrap_or(false) {
                return;
            }
            let all: Vec<_> = w
                .peek(d.entries)
                .unwrap_or_default()
                .into_iter()
                .filter(|(x, _)| *x != id)
                .collect();
            w.set(d.entries, all);
        }
        _ => {}
    }
}

/// Ctrl+Z and Ctrl+Shift+Z on a chip (E41): the last confirmed step undone or redone, shown at
/// once like any change.
fn undo_key(w: &mut World, st: &Rc<State>, ks: u32, mods: Mods) -> bool {
    let z = ks == keysym::LOWER_Z || ks == keysym::UPPER_Z;
    if !z || !mods.has(Mods::CTRL) {
        return false;
    }
    let Some(sv) = st.saved() else { return false };
    let redo = mods.has(Mods::SHIFT);
    let step = if redo {
        sv.redo.borrow_mut().pop()
    } else {
        sv.undo.borrow_mut().pop()
    };
    let Some(step) = step else { return true };
    let (entry, retract) = match (&step, redo) {
        (Step::Add { entry, row }, false) | (Step::Remove { entry, row }, true) => {
            (entry.clone(), *row)
        }
        (Step::Add { entry, .. }, true) | (Step::Remove { entry, .. }, false) => {
            (entry.clone(), None)
        }
    };
    let tag = if redo {
        Tag::Redo(step.clone())
    } else {
        Tag::Undo(step.clone())
    };
    let retracting = matches!(
        (&step, redo),
        (Step::Add { .. }, false) | (Step::Remove { .. }, true)
    );
    if retracting {
        let Some(r) = retract else {
            if redo {
                sv.redo.borrow_mut().push(step)
            } else {
                sv.undo.borrow_mut().push(step)
            }
            return true;
        };
        let key = w
            .store
            .subs
            .get(&sv.sub)
            .and_then(|s| s.records.iter().find(|(_, x)| **x == r).map(|(k, _)| *k))
            .unwrap_or(r);
        let id = sv.outbox.send(
            w,
            Action::Retract {
                record: sv.record,
                assertion: r,
            },
        );
        let mut h = w.peek(sv.hidden).unwrap_or_default();
        h.push((key, id, entry, tag));
        w.set(sv.hidden, h);
    } else {
        let id = sv.outbox.send(w, assert_action(sv.record, &entry));
        let mut p = w.peek(sv.pending).unwrap_or_default();
        p.push((id, entry, tag));
        w.set(sv.pending, p);
    }
    true
}

/// Receipts (saved mode): an added assertion stays a chip until a row shows it; a refusal takes it
/// away and returns its text to the input with the reason (E36 changed). A refused removal brings
/// its chip back. A confirmed change becomes a step to undo (E41); a refused undo keeps its step.
fn receipts(w: &mut World, st: &Rc<State>) {
    let s = st.clone();
    w.effect(move |w| {
        let Some(sv) = s.saved() else { return };
        let pending = w.get(sv.pending);
        let rows = w.read(sv.rows);
        let mut keep = Vec::with_capacity(pending.len());
        let mut back: Vec<String> = Vec::new();
        let mut reason: Option<Arc<str>> = None;
        for (id, e, tag) in pending.iter().cloned() {
            let shown = rows.iter().find(|&&(_, r)| s.shows(w, r, &e)).map(|x| x.1);
            match (sv.outbox.outcome(w, id), shown) {
                (Some(Outcome::Refused(m)), _) => {
                    match tag {
                        Tag::New => back.push(syntax::entry_text(&e)),
                        Tag::Undo(step) => sv.undo.borrow_mut().push(step),
                        Tag::Redo(step) => sv.redo.borrow_mut().push(step),
                    }
                    reason = Some(m);
                }
                (Some(Outcome::Accepted(_)) | None, Some(r)) => match tag {
                    Tag::New => {
                        sv.undo.borrow_mut().push(Step::Add {
                            entry: e,
                            row: Some(r),
                        });
                        sv.redo.borrow_mut().clear();
                    }
                    Tag::Undo(_) => sv.redo.borrow_mut().push(Step::Remove {
                        entry: e,
                        row: Some(r),
                    }),
                    Tag::Redo(_) => sv.undo.borrow_mut().push(Step::Add {
                        entry: e,
                        row: Some(r),
                    }),
                },
                _ => keep.push((id, e, tag)),
            }
        }
        let hidden = w.get(sv.hidden);
        let mut still = Vec::with_capacity(hidden.len());
        let keys = w.sub_keys(sv.sub);
        for (k, id, e, tag) in hidden.iter().cloned() {
            match sv.outbox.outcome(w, id) {
                Some(Outcome::Refused(m)) => {
                    match tag {
                        Tag::Undo(step) => sv.undo.borrow_mut().push(step),
                        Tag::Redo(step) => sv.redo.borrow_mut().push(step),
                        Tag::New => {}
                    }
                    reason = Some(m);
                }
                _ if !keys.contains(&k) => match tag {
                    Tag::New => {
                        sv.undo.borrow_mut().push(Step::Remove {
                            entry: e,
                            row: None,
                        });
                        sv.redo.borrow_mut().clear();
                    }
                    Tag::Undo(_) => sv.redo.borrow_mut().push(Step::Add {
                        entry: e,
                        row: None,
                    }),
                    Tag::Redo(_) => sv.undo.borrow_mut().push(Step::Remove {
                        entry: e,
                        row: None,
                    }),
                },
                _ => still.push((k, id, e, tag)),
            }
        }
        if keep.len() != pending.len() {
            w.set(sv.pending, keep);
        }
        if still.len() != hidden.len() {
            w.set(sv.hidden, still);
        }
        if let Some(m) = reason {
            w.set(s.notice, m);
        }
        if !back.is_empty() {
            let input = s.input.get();
            let typed = kit::field_text(w, input);
            let mut t = back.join(", ");
            if !typed.is_empty() {
                t.push_str(", ");
                t.push_str(&typed);
            }
            w.untrack(|w| kit::set_field_text(w, input, &t));
        }
    });
}

fn close_popup(w: &mut World, st: &State) {
    st.asked.borrow_mut().take();
    if w.peek(st.popup).flatten().is_some() {
        w.set(st.popup, None);
    }
    if w.store.subs.remove(&st.completion).is_some() {
        w.store
            .out
            .push(Request::Unsubscribe { sub: st.completion });
    }
}

/// Hides the list until the text changes (Escape, a taken suggestion).
fn dismiss(w: &mut World, st: &State) {
    let text: Arc<str> = w
        .field_text(st.input.get())
        .map(Arc::from)
        .unwrap_or_else(|| Arc::from(""));
    *st.dismissed.borrow_mut() = Some(text);
    close_popup(w, st);
}

/// Shows the completions of the word at the caret, re-issuing the query when the word changes
/// (the older one is cancelled, `05k`); hides them where there is no word, and keeps them hidden
/// after Escape or a taken suggestion until the text changes (E23–E30).
fn follow(w: &mut World, st: &State, text: &Arc<str>, caret: usize) {
    if st.dismissed.borrow().as_ref().is_some_and(|d| d == text) {
        return;
    }
    st.dismissed.borrow_mut().take();
    let Some((start, end, kind, unit, typed)) = word_at(text, caret) else {
        close_popup(w, st);
        return;
    };
    let sub = st.completion;
    let ask = (kind, typed.clone());
    if st.asked.borrow().as_ref() != Some(&ask) {
        if w.store.subs.contains_key(&sub) {
            w.store.out.push(Request::Unsubscribe { sub });
        }
        let ids: Vec<FieldId> = COMPLETION_FIELDS
            .iter()
            .filter_map(|n| w.schema.id(n))
            .collect();
        w.subscribe(
            sub,
            completion_query(kind, &typed),
            SubDemand {
                live: true,
                window: 0..COMPLETIONS,
                fields: ids.into(),
                keys_only: false,
            },
        );
        *st.asked.borrow_mut() = Some(ask);
        w.set(st.highlight, 0);
    }
    w.set(
        st.popup,
        Some(Popup {
            kind,
            unit,
            start,
            end,
        }),
    );
}

/// The completions shown: (label, what is inserted).
fn options(w: &mut World, st: &State) -> Vec<(Arc<str>, String)> {
    let Some(p) = w.get(st.popup) else {
        return Vec::new();
    };
    let sub = st.completion;
    let keys: Vec<RowKey> = w
        .sub_keys(sub)
        .into_iter()
        .take(COMPLETIONS as usize)
        .collect();
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let n = st.names;
    let mut out = Vec::new();
    for k in keys {
        let r = recs.get(&k).copied().unwrap_or(k);
        let t = |w: &mut World, f: Option<FieldId>| {
            f.map(|f| w.cell(r, f).display()).unwrap_or_default()
        };
        match p.kind {
            Complete::Records => {
                let (slug, head) = (t(w, n.slug), t(w, n.head));
                if slug.is_empty() {
                    continue;
                }
                let label = if head.is_empty() {
                    format!("@{slug} · {slug} · #{r}")
                } else {
                    format!("@{slug} · {head}")
                };
                out.push((label.into(), format!("@{}", syntax::show_name(&slug))));
            }
            Complete::Concepts => {
                let (name, orig, id) = (t(w, n.name), t(w, n.original), t(w, n.concept_id));
                if name.is_empty() {
                    continue;
                }
                let label = format!("#{name} · {orig} · {id}");
                let insert = if p.unit {
                    format!("@{}", syntax::show_name(&name))
                } else if id.is_empty() {
                    format!("#{}", syntax::show_name(&name))
                } else {
                    format!("#{} ^{id}", syntax::show_name(&name))
                };
                out.push((label.into(), insert));
            }
        }
    }
    out
}

/// Takes completion `i`: only the word at the caret (and one space after it) is replaced by it
/// and a space; the caret goes after it; the list hides until the next change (E28, E30).
fn take(w: &mut World, st: &State, i: usize) {
    let Some(p) = w.peek(st.popup).flatten() else {
        return;
    };
    let Some((_, insert)) = w.untrack(|w| options(w, st)).into_iter().nth(i) else {
        return;
    };
    let input = st.input.get();
    {
        let World { fields, text, .. } = &mut *w;
        if let Some(fs) = fields.get_mut(&input) {
            let t = fs.field.text();
            let end = if t[p.end..].starts_with(' ') {
                p.end + 1
            } else {
                p.end
            };
            let _ = fs
                .field
                .apply_splice(text, p.start, end - p.start, &format!("{insert} "));
        }
    }
    w.field_changed(input);
    dismiss(w, st);
}

/// Keys on the input before its own editing (E27, E28, E30, E31, E44): with the list open, Down
/// and Up move the highlight, Tab and Enter take it, Escape hides the list; a disabled draft
/// takes no key.
fn completion_key(w: &mut World, st: &Rc<State>, _n: NodeIdx, ks: u32, mods: Mods) -> bool {
    if let Src::Draft(d) = &st.src
        && w.peek(d.disabled).unwrap_or(false)
    {
        return !matches!(ks, keysym::TAB);
    }
    if w.peek(st.popup).flatten().is_none() || mods.has(Mods::CTRL) || mods.has(Mods::ALT) {
        return false;
    }
    let count = w.untrack(|w| options(w, st)).len() as u32;
    let hl = w.peek(st.highlight).unwrap_or(0);
    match ks {
        keysym::TAB | keysym::RETURN if count > 0 && !mods.has(Mods::SHIFT) => {
            take(w, st, hl as usize);
            true
        }
        keysym::DOWN => {
            w.set(st.highlight, (hl + 1).min(count.saturating_sub(1)));
            true
        }
        keysym::UP => {
            w.set(st.highlight, hl.saturating_sub(1));
            true
        }
        keysym::ESCAPE => {
            dismiss(w, st);
            true
        }
        _ => false,
    }
}

/// The completion list (E26, E27, E30): at most 12 buttons, as the product's: full width, at
/// least 28 px tall, 4 px padding, a 14 px label, the highlighted one on the accent; at most
/// 220 px tall, scrolling. A click takes any.
fn suggestions(w: &mut World, col: NodeIdx, st: &Rc<State>) {
    let s = st.clone();
    let any = w.memo(move |w| !options(w, &s).is_empty());
    let s = st.clone();
    w.effect(move |w| {
        if !w.read(any) {
            return;
        }
        let slot = w.node(
            col,
            NodeKind::Scroll,
            LayoutStyle {
                max: [f32::INFINITY, 220.0],
                ..LayoutStyle::column().w(Sizing::Fill(1.0)).scroll_y()
            },
            Visual::NONE,
        );
        let s = s.clone();
        w.effect(move |w| {
            let opts = options(w, &s);
            let hl = w.get(s.highlight) as usize;
            for (i, (label, _)) in opts.into_iter().enumerate() {
                let s2 = s.clone();
                let fill = if i == hl { kit::ACCENT } else { 0 };
                let b = w.node(
                    slot,
                    NodeKind::Box,
                    LayoutStyle {
                        min: [0.0, 28.0],
                        ..LayoutStyle::row().w(Sizing::Fill(1.0)).pad(4.0)
                    },
                    Visual {
                        fill,
                        ..kit::button_visual()
                    },
                );
                w.label(b, LayoutStyle::default(), kit::text(kit::BODY, kit::INK), &label);
                lince_controls::look::make_button(w, b, Some(label.clone()), move |w| {
                    take(w, &s2, i)
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_at_the_caret_and_what_it_completes() {
        assert_eq!(
            word_at("#dep", 4).map(|x| (x.0, x.1, x.2, x.4)),
            Some((0, 4, Complete::Concepts, "dep".into()))
        );
        assert_eq!(
            word_at("#planned @pro", 13).map(|x| (x.2, x.3, x.4)),
            Some((Complete::Records, false, "pro".into()))
        );
        assert_eq!(
            word_at("#cost: 12 @k", 12).map(|x| (x.2, x.3)),
            Some((Complete::Concepts, true)),
            "an @ after a quantity is a unit"
        );
        assert_eq!(word_at("#cost: 12", 9), None, "numbers get no completion");
        assert_eq!(word_at("#x ^c_1", 7), None);
        assert_eq!(
            word_at("#\"saved geo", 11).map(|x| (x.0, x.4)),
            Some((0, "saved geo".into())),
            "a quoted term stays one word"
        );
        assert_eq!(word_at("#a, @sl", 7).map(|x| x.2), Some(Complete::Records));
    }

    #[test]
    fn a_draft_chip_shows_the_exact_concept_when_one_was_taken() {
        let e = syntax::Entry {
            concept: "planned".into(),
            pinned: Some("c_9".into()),
            target: None,
            address: None,
            amount: Some("2".into()),
            unit: None,
        };
        assert_eq!(entry_chip(&e), "#c_9: 2");
        let typed = syntax::Entry { pinned: None, ..e };
        assert_eq!(entry_chip(&typed), "#planned: 2");
        assert_eq!(
            entry_json(&typed),
            r#"{"concept":"planned","pinned":null,"target":null,"address":null,"amount":"2","unit":null}"#
        );
    }
}
