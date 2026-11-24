//! The assertion editor (E1–E48), saved mode: one Record's assertions as chips, and an input that
//! adds what is typed in the assertion syntax.
//!
//! The chips are the rows of the Record's assertion query, read from their cells (resolved names
//! included, so a renamed slug is one patch, E11). Edits are shown at once (`05f` §8): an added
//! assertion is a chip before the backend answers, a removed one leaves at once, changes overlap,
//! and a refusal brings back what it refused with its reason in the notice line (E33, E36, E38,
//! E40 changed). Completions follow the text and the caret: a query of at most 12 rows for the
//! word at the caret, re-issued as it changes (the older one cancelled); Tab or Enter take the
//! highlighted one, Down and Up move the highlight, Escape hides the list until the text changes
//! (E23–E30).

use super::{completion_query, rows_query, syntax, Complete, COMPLETIONS, COMPLETION_FIELDS, ROW_FIELDS};
use crate::kit;
use crate::outbox::{Action, Outbox, Outcome};
use lince_content::bus::{FieldId, RecordId, Request, RowKey, SubDemand, SubId};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// Characters the input holds (E6).
pub const INPUT_MAX: usize = 65_536;

/// The settings of an assertion editor.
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

/// A chip: a confirmed assertion row, or an added one the backend has not shown yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Chip {
    Row(RowKey),
    Pending(u64),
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

/// The completion list as it stands: what it completes, the word's byte range in the input.
#[derive(Clone, Debug, PartialEq)]
struct Popup {
    kind: Complete,
    unit: bool,
    start: usize,
    end: usize,
}

struct State {
    def: EditorDef,
    f: Fields,
    names: Fields2,
    outbox: Rc<Outbox>,
    /// Assertions added here and not yet shown by the backend: (action, entry).
    pending: Signal<Vec<(u64, syntax::Entry)>>,
    /// Assertions removed here and not yet gone from the rows: (row, action).
    hidden: Signal<Vec<(RowKey, u64)>>,
    /// The confirmed rows shown: (row key, the assertion's Record id), without the hidden ones.
    rows: Memo<Vec<(RowKey, RecordId)>>,
    notice: Signal<Arc<str>>,
    popup: Signal<Option<Popup>>,
    highlight: Signal<u32>,
    input: std::cell::Cell<NodeIdx>,
    /// The text at which the list was hidden (Escape, or a suggestion taken): it stays hidden
    /// until the text changes (E30).
    dismissed: std::cell::RefCell<Option<Arc<str>>>,
    /// The completion query last issued: (kind, text matched).
    asked: std::cell::RefCell<Option<(Complete, String)>>,
}

#[derive(Clone, Copy)]
struct Fields2 {
    name: Option<FieldId>,
    original: Option<FieldId>,
    concept_id: Option<FieldId>,
    slug: Option<FieldId>,
    head: Option<FieldId>,
}

impl State {
    fn text(&self, w: &mut World, r: RecordId, f: Option<FieldId>) -> Option<Arc<str>> {
        f.map(|f| w.cell(r, f).display()).filter(|s| !s.is_empty())
    }

    /// The chip text of a confirmed row (E9, E11).
    fn row_text(&self, w: &mut World, r: RecordId) -> String {
        let pred = self.text(w, r, self.f.predicate).or_else(|| self.text(w, r, self.f.predicate_id)).unwrap_or_default();
        let (t, a, q, u) = (self.text(w, r, self.f.target), self.text(w, r, self.f.address), self.text(w, r, self.f.amount), self.text(w, r, self.f.unit));
        syntax::chip_text(&pred, t.as_deref(), a.as_deref(), q.as_deref(), u.as_deref())
    }

    /// Whether a confirmed row shows this added entry.
    fn shows(&self, w: &mut World, r: RecordId, e: &syntax::Entry) -> bool {
        let pred = self.text(w, r, self.f.predicate).unwrap_or_default();
        let pid = self.text(w, r, self.f.predicate_id).unwrap_or_default();
        let concept_ok = match &e.pinned {
            Some(p) => &*pid == p.as_str(),
            None => &*pred == e.concept.as_str() || &*pid == e.concept.as_str(),
        };
        concept_ok && self.text(w, r, self.f.target).as_deref() == e.target.as_deref() && self.text(w, r, self.f.amount).as_deref() == e.amount.as_deref()
    }
}

/// The settings' field ids, by name.
fn fields(w: &World) -> (Fields, Fields2) {
    let id = |n: &str| w.schema.id(n);
    (
        Fields { predicate: id("predicate"), predicate_id: id("predicate_id"), target: id("target"), address: id("address"), amount: id("amount"), unit: id("unit_name") },
        Fields2 { name: id("name"), original: id("original_name"), concept_id: id("concept_id"), slug: id("slug"), head: id("head") },
    )
}

/// The word at the caret and what it completes (E23, E24): words split at whitespace, `,`, `;`
/// and `:` outside quotes; a word starting with `^`, a digit or `-` gets none. Returns its byte
/// range, the kind, whether it is a unit, and the text to match (without `#`, `@` and quotes,
/// trimmed, lower-cased).
pub fn word_at(text: &str, caret: usize) -> Option<(usize, usize, Complete, bool, String)> {
    let b = text.as_bytes();
    let caret = caret.min(b.len());
    // Word boundaries, respecting quotes, by one pass over the text.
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
    let typed: String = text[s..caret].trim_start_matches(['#', '@']).replace('"', "").trim().to_lowercase();
    if first != '@' {
        return Some((s, e, Complete::Concepts, false, typed));
    }
    // An "@" after a quantity is a unit; otherwise a target (E24). Walk back to the concept
    // that owns this word: a ":" met first means a quantity came between.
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
    Some((s, e, if unit { Complete::Concepts } else { Complete::Records }, unit, typed))
}

/// An assertion editor under `parent` (embeddable in a Record's card or form).
pub fn editor(w: &mut World, parent: NodeIdx, def: EditorDef, outbox: Rc<Outbox>) {
    let (f, names) = fields(w);
    if !w.store.subs.contains_key(&def.sub) {
        let ids: Vec<FieldId> = ROW_FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
        w.subscribe(def.sub, rows_query(def.record), SubDemand { live: true, window: 0..u32::MAX, fields: ids.into(), keys_only: false });
    }
    let (pending, hidden, notice, popup, highlight) = (w.signal(Vec::new()), w.signal(Vec::<(RowKey, u64)>::new()), w.signal(Arc::<str>::from("")), w.signal(None::<Popup>), w.signal(0u32));
    let sub = def.sub;
    let rows = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let h = w.get(hidden);
        let s = w.store.subs.get(&sub);
        keys.into_iter().filter(|k| !h.iter().any(|x| x.0 == *k)).map(|k| (k, s.and_then(|s| s.records.get(&k).copied()).unwrap_or(k))).collect::<Vec<_>>()
    });
    let st = Rc::new(State { def, f, names, outbox, pending, hidden, rows, notice, popup, highlight, input: std::cell::Cell::new(lince_content::rows::NIL), dismissed: std::cell::RefCell::new(None), asked: std::cell::RefCell::new(None) });
    let col = w.node(parent, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    kit::label(w, col, 13.0, kit::INK, "Assertions");
    if !def.editable {
        // E3: one line per assertion, "#predicate: quantity → object".
        let s = st.clone();
        kit::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), 13.0, kit::INK, "Assertions", move |w| {
            let rows = w.read(s.rows);
            let lines: Vec<String> = rows
                .into_iter()
                .map(|(_, r)| {
                    let pred = s.text(w, r, s.f.predicate).unwrap_or_default();
                    let mut l = format!("#{pred}");
                    if let Some(q) = s.text(w, r, s.f.amount) {
                        l.push_str(&format!(": {q}"));
                    }
                    if let Some(t) = s.text(w, r, s.f.target).or_else(|| s.text(w, r, s.f.address)) {
                        l.push_str(&format!(" → {t}"));
                    }
                    l
                })
                .collect();
            lines.join("\n").into()
        });
        return;
    }
    let bx = w.node(col, NodeKind::Box, LayoutStyle { min: [0.0, 36.0], ..LayoutStyle::column().w(Sizing::Fill(1.0)).pad(4.0).gap(4.0) }, Visual { fill: kit::SURFACE, border: 1.0, border_colour: kit::ACCENT, radius: 6.0, shadow: None });
    let chips = w.node(bx, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    let s = st.clone();
    let s2 = st.clone();
    kit::keyed(
        w,
        chips,
        move |w| {
            let mut v: Vec<Chip> = w.read(s.rows).into_iter().map(|(k, _)| Chip::Row(k)).collect();
            v.extend(w.get(s.pending).into_iter().map(|(id, _)| Chip::Pending(id)));
            v
        },
        move |w, parent, chip| chip_rows(w, parent, chip, &s2),
    );
    // The input, always last (E5, E6).
    let input = w.field(bx, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), Visual::NONE, kit::text(16.0, kit::INK), lince_content::world::FieldBinding::Local, false);
    w.semantics(input, Semantics { role: Role::TextInput, name: Some("Assertions".into()), ..Default::default() });
    if let Some(fs) = w.fields.get_mut(&input) {
        fs.field.max_chars = INPUT_MAX;
    }
    st.input.set(input);
    let s = st.clone();
    kit::on_submit(w, input, move |w| add(w, &s));
    let s = st.clone();
    w.rows.handlers.entry(input).or_default().key = Some(Rc::new(move |w: &mut World, n, ks, _repeat| completion_key(w, &s, n, ks)));
    // Completion follows the field's text and caret (E23).
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, caret)) = w.field_value(input) else { return };
        w.untrack(|w| follow(w, &s, &text, caret));
    });
    // The suggestions, then the notice line (E8).
    suggestions(w, col, &st);
    let s = st.clone();
    let note = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(13.0, kit::DANGER), move |w| w.get(s.notice));
    w.semantics(note, Semantics { role: Role::Label, name: Some("notice".into()), ..Default::default() });
    receipts(w, &st);
}

/// One chip (E9, E13, E14): its text and, for a confirmed assertion, "×" ("Remove this
/// assertion"). Its text follows its cells: a renamed target updates it in place (E11).
fn chip_rows(w: &mut World, parent: NodeIdx, chip: Chip, st: &Rc<State>) -> NodeIdx {
    let row = w.owner_node(parent, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0).pad(2.0), Visual { fill: kit::PANEL, radius: 6.0, ..Visual::NONE });
    let s = st.clone();
    let t = w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(16.0, kit::INK), move |w| match chip {
        Chip::Row(k) => {
            let r = w.store.subs.get(&s.def.sub).and_then(|x| x.records.get(&k).copied()).unwrap_or(k);
            s.row_text(w, r).into()
        }
        Chip::Pending(id) => w.get(s.pending).into_iter().find(|(x, _)| *x == id).map_or_else(String::new, |(_, e)| syntax::chip_text(&e.concept, e.target.as_deref(), e.address.as_deref(), e.amount.as_deref(), e.unit.as_deref())).into(),
    });
    w.semantics(t, Semantics { role: Role::Label, ..Default::default() });
    if let Chip::Row(k) = chip {
        let s = st.clone();
        let x = kit::button(w, row, "×", move |w| remove(w, &s, k));
        w.semantics(x, Semantics { role: Role::Button, name: Some("Remove this assertion".into()), ..Default::default() });
    }
    row
}

/// Enter: what was typed is parsed whole; its assertions are chips at once (E31–E33).
fn add(w: &mut World, st: &Rc<State>) {
    let input = st.input.get();
    let text = kit::field_text(w, input);
    if text.is_empty() {
        return;
    }
    match syntax::parse(&text) {
        Err(m) => w.set(st.notice, Arc::from(m)),
        Ok(entries) => {
            let mut p = w.peek(st.pending).unwrap_or_default();
            for e in entries {
                let id = st.outbox.send(w, Action::Assert {
                    record: st.def.record,
                    concept: e.concept.as_str().into(),
                    pinned: e.pinned.as_deref().map(Arc::from),
                    target: e.target.as_deref().map(Arc::from),
                    address: e.address.as_deref().map(Arc::from),
                    amount: e.amount.as_deref().map(Arc::from),
                    unit: e.unit.as_deref().map(Arc::from),
                });
                p.push((id, e));
            }
            w.set(st.pending, p);
            w.set(st.notice, Arc::from(""));
            kit::set_field_text(w, input, "");
        }
    }
}

/// "×": the chip leaves at once (E40 changed).
fn remove(w: &mut World, st: &Rc<State>, key: RowKey) {
    let r = w.store.subs.get(&st.def.sub).and_then(|s| s.records.get(&key).copied()).unwrap_or(key);
    let id = st.outbox.send(w, Action::Retract { record: st.def.record, assertion: r });
    let mut h = w.peek(st.hidden).unwrap_or_default();
    h.push((key, id));
    w.set(st.hidden, h);
}

/// Receipts: an added assertion stays a chip until a row shows it; a refusal takes it away and
/// returns its text to the input with the reason (E36 changed). A refused removal brings its
/// chip back.
fn receipts(w: &mut World, st: &Rc<State>) {
    let s = st.clone();
    w.effect(move |w| {
        let pending = w.get(s.pending);
        let rows = w.read(s.rows);
        let mut keep = Vec::with_capacity(pending.len());
        let mut back: Vec<String> = Vec::new();
        let mut reason: Option<Arc<str>> = None;
        for (id, e) in pending.iter().cloned() {
            let shown = rows.iter().any(|&(_, r)| s.shows(w, r, &e));
            match s.outbox.outcome(w, id) {
                Some(Outcome::Refused(m)) => {
                    back.push(syntax::entry_text(&e));
                    reason = Some(m);
                }
                Some(Outcome::Accepted(_)) if shown => {}
                None if shown => {}
                _ => keep.push((id, e)),
            }
        }
        let hidden = w.get(s.hidden);
        let mut still = Vec::with_capacity(hidden.len());
        let keys = w.sub_keys(s.def.sub);
        for (k, id) in hidden.iter().copied() {
            match s.outbox.outcome(w, id) {
                Some(Outcome::Refused(m)) => {
                    reason = Some(m);
                }
                _ if !keys.contains(&k) => {}
                _ => still.push((k, id)),
            }
        }
        if keep.len() != pending.len() {
            w.set(s.pending, keep);
        }
        if still.len() != hidden.len() {
            w.set(s.hidden, still);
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

// ── completion ───────────────────────────────────────────────────────────────────────────────

fn close_popup(w: &mut World, st: &State) {
    st.asked.borrow_mut().take();
    if w.peek(st.popup).flatten().is_some() {
        w.set(st.popup, None);
    }
    if w.store.subs.remove(&st.def.completion).is_some() {
        w.store.out.push(Request::Unsubscribe { sub: st.def.completion });
    }
}

/// Hides the list until the text changes (Escape, a taken suggestion).
fn dismiss(w: &mut World, st: &State) {
    let text: Arc<str> = w.field_text(st.input.get()).map(Arc::from).unwrap_or_else(|| Arc::from(""));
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
    let sub = st.def.completion;
    let ask = (kind, typed.clone());
    if st.asked.borrow().as_ref() != Some(&ask) {
        if w.store.subs.contains_key(&sub) {
            w.store.out.push(Request::Unsubscribe { sub });
        }
        let ids: Vec<FieldId> = COMPLETION_FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
        w.subscribe(sub, completion_query(kind, &typed), SubDemand { live: true, window: 0..COMPLETIONS, fields: ids.into(), keys_only: false });
        *st.asked.borrow_mut() = Some(ask);
        w.set(st.highlight, 0);
    }
    w.set(st.popup, Some(Popup { kind, unit, start, end }));
}

/// The completions shown: (label, what is inserted).
fn options(w: &mut World, st: &State) -> Vec<(Arc<str>, String)> {
    let Some(p) = w.get(st.popup) else { return Vec::new() };
    let sub = st.def.completion;
    let keys: Vec<RowKey> = w.sub_keys(sub).into_iter().take(COMPLETIONS as usize).collect();
    let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
    let n = st.names;
    let mut out = Vec::new();
    for k in keys {
        let r = recs.get(&k).copied().unwrap_or(k);
        let t = |w: &mut World, f: Option<FieldId>| f.map(|f| w.cell(r, f).display()).unwrap_or_default();
        match p.kind {
            Complete::Records => {
                let (slug, head) = (t(w, n.slug), t(w, n.head));
                if slug.is_empty() {
                    continue;
                }
                let label = if head.is_empty() { format!("@{slug} · {slug} · #{r}") } else { format!("@{slug} · {head}") };
                out.push((label.into(), format!("@{}", syntax::show_name(&slug))));
            }
            Complete::Concepts => {
                let (name, orig, id) = (t(w, n.name), t(w, n.original), t(w, n.concept_id));
                if name.is_empty() {
                    continue;
                }
                let label = format!("#{name} · {orig} · {id}");
                let insert = if p.unit { format!("@{}", syntax::show_name(&name)) } else if id.is_empty() { format!("#{}", syntax::show_name(&name)) } else { format!("#{} ^{id}", syntax::show_name(&name)) };
                out.push((label.into(), insert));
            }
        }
    }
    out
}

/// Takes completion `i`: only the word at the caret (and one space after it) is replaced by it
/// and a space; the caret goes after it; the list hides until the next change (E28, E30).
fn take(w: &mut World, st: &State, i: usize) {
    let Some(p) = w.peek(st.popup).flatten() else { return };
    let Some((_, insert)) = w.untrack(|w| options(w, st)).into_iter().nth(i) else { return };
    let input = st.input.get();
    let edit = {
        let World { fields, text, .. } = &mut *w;
        fields.get_mut(&input).map(|fs| {
            let t = fs.field.text();
            let end = if t[p.end..].starts_with(' ') { p.end + 1 } else { p.end };
            fs.field.apply_splice(text, p.start, end - p.start, &format!("{insert} "))
        })
    };
    let _ = edit;
    w.field_changed(input);
    dismiss(w, st);
}

/// Keys on the input before its own editing (E27, E28, E30, E31): with the list open, Down and
/// Up move the highlight, Tab and Enter take it, Escape hides the list.
fn completion_key(w: &mut World, st: &Rc<State>, _n: NodeIdx, ks: u32) -> bool {
    if w.peek(st.popup).flatten().is_none() {
        return false;
    }
    let count = w.untrack(|w| options(w, st)).len() as u32;
    let hl = w.peek(st.highlight).unwrap_or(0);
    match ks {
        keysym::TAB | keysym::RETURN if count > 0 => {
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

/// The completion list (E26, E27, E30): at most 12 buttons, the highlighted one on the accent
/// background; a click takes any.
fn suggestions(w: &mut World, col: NodeIdx, st: &Rc<State>) {
    let slot = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let opts = options(w, &s);
        let hl = w.get(s.highlight) as usize;
        for (i, (label, _)) in opts.into_iter().enumerate() {
            let s2 = s.clone();
            let b = kit::button(w, slot, &label, move |w| take(w, &s2, i));
            if i == hl {
                w.set_visual(b, Visual { fill: kit::SELECTED, radius: 4.0, ..Visual::NONE });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_at_the_caret_and_what_it_completes() {
        assert_eq!(word_at("#dep", 4).map(|x| (x.0, x.1, x.2, x.4)), Some((0, 4, Complete::Concepts, "dep".into())));
        assert_eq!(word_at("#planned @pro", 13).map(|x| (x.2, x.3, x.4)), Some((Complete::Records, false, "pro".into())));
        assert_eq!(word_at("#cost: 12 @k", 12).map(|x| (x.2, x.3)), Some((Complete::Concepts, true)), "an @ after a quantity is a unit");
        assert_eq!(word_at("#cost: 12", 9), None, "numbers get no completion");
        assert_eq!(word_at("#x ^c_1", 7), None);
        assert_eq!(word_at("#\"saved geo", 11).map(|x| (x.0, x.4)), Some((0, "saved geo".into())), "a quoted term stays one word");
        assert_eq!(word_at("#a, @sl", 7).map(|x| x.2), Some(Complete::Records));
    }
}
