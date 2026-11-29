//! The Frequency Castle (parity F): the Cell's shared frequencies — the named recurring clocks that
//! rules, Signals, Programs, habits and the Calendar read — each with its schedule and a countdown
//! to its next beat, as the scheduler armed it. A simple form creates one ("every N units",
//! optionally moving forward to chosen weekdays, from a starting date), edits the cadence of the
//! schedules it can express, renames the others, and a frequency nothing uses is deleted after a
//! question.
//!
//! Changed from the earlier castle: one live list ([`FREQUENCIES`]) in one continuous list of rows (F24 changed),
//! paused while the castle is not shown (F12 changed); a row's countdown reads the shared second
//! only while the row exists and has a beat (F21 changed); a save and a deletion are changes
//! answered by their own receipts — a deleted row goes at once and comes back with the reason on a
//! refusal (F48, F54 changed); refusals show their plain reason (F50 changed). What the form's
//! texts mean is the Cell's to say: the draft travels as it is and the Program builds the
//! definition from it.

use crate::actions::LifeAction;
use crate::civil;
use crate::clock::Clock;
use crate::form::{self, Texts, plain};
use lince_content::bus::{RecordId, SubId, Value};
use lince_content::reactive::{EventName, Host, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look::{self, ACCENT, INK, MUTED};
use serde_json::{Value as J, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The live list of frequencies the viewer may read, by slug (F7–F8): one row each, with `slug`,
/// `quantity` and `life_data`: `{"name", "revision", "status", "schedule" (its
/// schedule in words, F18–F19), "next_at_ms" (null: no scheduled beat), "next" (the beat in the
/// device's time, "2026-09-20 09:00:00.000 -03:00"; null: out of range), "edit" (the draft that
/// edits it), "edit_date" (what "Next date" holds for it now, F41–F42, F46), "zone" (a calendar
/// schedule's time zone, or null)}`.
///
/// A draft is `{"uid", "revision", "original", "fields": [slug, name, every, next date],
/// "original_fields", "cadence_editable": bool, "weekdays": ["monday", …], "original_weekdays"}`;
/// what the tool does not edit is passed back as given.
pub const FREQUENCIES: &str = "frequencies";
/// Saves the draft sent as the form (F30–F50): a new frequency, or the one the draft edits.
pub const SAVE: &str = "frequency.save";
/// Deletes the frequency it is sent on (F54–F55).
pub const DELETE: &str = "frequency.delete";
/// A named event when a frequency was saved (F59 changed): its slug (`Arc<str>`).
pub const SAVED: &str = "frequency-saved";
/// The operation reported when a frequency was saved (F59).
pub const OP_SAVE: &str = "save a frequency";
/// A new castle's size (F2).
pub const SIZE: [f32; 2] = [940.0, 700.0];
/// The longest filter and the longest field, in characters (F23, F29).
pub const MAX_FILTER_CHARS: usize = 256;
pub const MAX_FIELD_CHARS: usize = 256;
/// The largest draft saved with a castle, in bytes (F57).
pub const MAX_DRAFT_BYTES: usize = 262_144;

const DAYS: [(&str, &str); 7] = [("Mon", "monday"), ("Tue", "tuesday"), ("Wed", "wednesday"), ("Thu", "thursday"), ("Fri", "friday"), ("Sat", "saturday"), ("Sun", "sunday")];
const EMPTY: &str = "No frequencies found. Use + to create one.";
const ONE_DRAFT: &str = "Save or cancel this draft first";
const KEPT: &str = "This calendar or parameter-based schedule is kept unchanged when renaming.";
const QUESTION: &str = "Delete this frequency? Frequencies used by rules, Signals, or Programs cannot be deleted.";
const EVERY: &str = "Every · e.g. 1 month + 1 day or 1 day + 10s + 100ms";
const MOVE: &str = "Then move forward to · no selection means any weekday";
/// The form's texts.
const NAME: usize = 0;
const SLUG: usize = 1;
const INTERVAL: usize = 2;
const DATE: usize = 3;
const ROW_H: f32 = 48.0;

/// The castle's settings, saved with the workspace (F56): the filter and the open draft.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrequencyDef {
    pub sub: SubId,
    pub filter: Arc<str>,
    /// The open draft, as JSON.
    pub draft: Option<Arc<str>>,
}

/// An instant in UTC with milliseconds: "2026-11-27T10:00:00.000Z" (F26).
pub fn utc_millis(ms: i64) -> String {
    let (y, mo, d) = civil::civil_from_days(ms.div_euclid(civil::DAY));
    format!("{y:04}-{mo:02}-{d:02}T{}.{:03}Z", civil::hh_mm_ss(ms, 0), ms.rem_euclid(1000))
}

/// The time left until a beat (F20): "1d 02h 03m 04s", rounded up to whole seconds, or "Due now".
pub fn time_left(next_at_ms: i64, now_ms: i64) -> String {
    let s = next_at_ms.saturating_sub(now_ms).max(0).saturating_add(999) / 1000;
    if s == 0 { "Due now".into() } else { format!("{}d {:02}h {:02}m {:02}s", s / 86_400, s / 3_600 % 24, s / 60 % 60, s % 60) }
}

/// A row's second line (F16, F20): "{schedule} | Next: {next}".
pub fn details(data: &J, now_ms: i64) -> String {
    let next = match (form::jint(data, "next_at_ms"), data.get("next").and_then(J::as_str)) {
        (None, _) => "No scheduled beat".to_string(),
        (Some(_), None) => "Date unavailable".to_string(),
        (Some(at), Some(written)) => format!("{written} · {}", time_left(at, now_ms)),
    };
    format!("{} | Next: {next}", form::jstr(data, "schedule"))
}

/// Whether the filter keeps a frequency (F23): any part of "{slug} {name} {status}", case and
/// surrounding spaces ignored.
pub fn matches(filter: &str, slug: &str, name: &str, status: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty() || format!("{slug} {name} {status}").to_lowercase().contains(&f)
}

/// A new frequency's draft (F26): "1 minute" from now.
pub fn new_draft(now_ms: i64) -> J {
    json!({ "uid": null, "revision": null, "original": null, "fields": ["", "", "1 minute", utc_millis(now_ms)], "original_fields": null, "cadence_editable": true, "weekdays": [], "original_weekdays": [] })
}

struct Kept {
    item: Cell<ItemId>,
    sub: SubId,
    clock: Rc<Clock>,
    filter: Signal<Arc<str>>,
    filter_text: RefCell<Arc<str>>,
    /// A draft is open (F27: one at a time).
    drafting: Signal<bool>,
    /// The draft as the Cell gave it: what the form does not edit.
    base: RefCell<J>,
    /// The frequency the draft edits.
    editing: Cell<Option<RecordId>>,
    /// Counts replacements of the draft, for what shows its shape.
    loaded: Signal<u32>,
    texts: Rc<Texts>,
    /// The chosen weekdays, a bit each from Monday.
    days: Signal<u8>,
    /// The row that asks whether to delete it (F52).
    asking: Signal<Option<RecordId>>,
    /// Frequencies deleted here and not yet confirmed (shown at once, F54 changed).
    hidden: Signal<Rc<Vec<RecordId>>>,
    status: Signal<Arc<str>>,
}

impl Kept {
    /// Puts `draft` in the form.
    fn load(&self, w: &mut World, draft: &J, editing: Option<RecordId>) {
        *self.base.borrow_mut() = draft.clone();
        self.editing.set(editing);
        let field = |i: usize| draft.get("fields").and_then(|f| f.get(i)).and_then(J::as_str).unwrap_or("").to_string();
        self.texts.set_all(w, &[&field(1), &field(0), &field(2), &field(3)]);
        let chosen = form::jlist(draft, "weekdays");
        let bits = DAYS.iter().enumerate().filter(|(_, d)| chosen.iter().any(|c| c.as_str() == Some(d.1))).fold(0u8, |b, (i, _)| b | (1 << i));
        w.set(self.days, bits);
        let n = w.peek(self.loaded).unwrap_or(0);
        w.set(self.loaded, n.wrapping_add(1));
    }

    /// The draft as the form holds it now.
    fn draft(&self, w: &World) -> J {
        let mut d = self.base.borrow().clone();
        let bits = w.peek(self.days).unwrap_or(0);
        let days: Vec<&str> = DAYS.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, d)| d.1).collect();
        if let Some(o) = d.as_object_mut() {
            o.insert("fields".into(), json!([&*self.texts.get(SLUG), &*self.texts.get(NAME), &*self.texts.get(INTERVAL), &*self.texts.get(DATE)]));
            o.insert("weekdays".into(), json!(days));
        }
        d
    }
}

/// The castles' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("frequency::Store").field("items", &self.kept.items()).finish()
    }
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &FrequencyDef, clock: &Rc<Clock>) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| {
            let k = Kept {
                item: Cell::new(item),
                sub: def.sub,
                clock: clock.clone(),
                filter: w.signal(def.filter.clone()),
                filter_text: RefCell::new(def.filter.clone()),
                drafting: w.signal(false),
                base: RefCell::new(J::Null),
                editing: Cell::new(None),
                loaded: w.signal(0),
                texts: Texts::new(w, &["", "", "1 minute", ""]),
                days: w.signal(0),
                asking: w.signal(None),
                hidden: w.signal(Rc::new(Vec::new())),
                status: w.signal(Arc::<str>::from("")),
            };
            // F56: a restored draft comes back as it was, its "Next date" included. The frequency
            // it edits is found again by its row when it is saved.
            if let Some(draft) = def.draft.as_deref().and_then(|d| serde_json::from_str::<J>(d).ok()).filter(|d| d.get("fields").is_some_and(J::is_array)) {
                k.load(w, &draft, None);
                w.set(k.drafting, true);
            }
            k
        })
    }

    /// The settings to save (F56).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<FrequencyDef> {
        let k = self.kept.get(w, item)?;
        let draft = w.peek(k.drafting).unwrap_or(false).then(|| Arc::<str>::from(k.draft(w).to_string())).filter(|d| d.len() <= MAX_DRAFT_BYTES);
        Some(FrequencyDef { sub: k.sub, filter: w.peek(k.filter)?, draft })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

fn say(w: &mut World, k: &Kept, msg: impl Into<Arc<str>>) {
    w.set(k.status, msg.into());
}

/// What the castle shares with its handlers.
struct Ctx {
    k: Rc<Kept>,
    scope: ScopeId,
    saved: EventName,
    fields: form::RowFields,
}

/// The builder of a Frequency Castle item.
pub fn frequency(store: Rc<Store>, clock: Rc<Clock>, def: FrequencyDef) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let k = store.kept(w, item, &def, &clock);
        k.item.set(item);
        let sub = k.sub;
        form::open_rows(w, item, sub, FREQUENCIES, "");
        let cx = Rc::new(Ctx { k: k.clone(), scope: w.current_scope(), saved: w.rt.event_name(SAVED), fields: form::RowFields::of(w) });
        // The rows the filter keeps (F23), without those deleted here and not yet confirmed.
        let c = cx.clone();
        let shown = w.memo(move |w| {
            let filter = w.get(c.k.filter);
            let hidden = w.get(c.k.hidden);
            let ids = form::row_ids(w, c.k.sub);
            Rc::new(ids.into_iter().filter(|id| !hidden.contains(id)).filter(|id| {
                let r = form::row(w, &c.fields, *id);
                matches(&filter, &r.slug, &r.name, form::jstr(&r.data, "status"))
            }).collect::<Vec<RecordId>>())
        });
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(6.0), Visual { fill: look::PANEL, radius: 8.0, ..Visual::NONE });
        look::block_input(w, col);
        header(w, col, &cx);
        // The draft's form first, when there is one (F4), made again when another draft is loaded.
        let c = cx.clone();
        form::part(w, col, 4.0, { let k = k.clone(); move |w| w.get(k.drafting).then(|| w.get(k.loaded)) }, move |w, slot, _| draft_form(w, slot, &c));
        // The delete question (F52): one row asks at a time.
        let c = cx.clone();
        form::part(w, col, 4.0, { let k = k.clone(); move |w| w.get(k.asking) }, move |w, slot, id| question(w, slot, &c, id));
        // F6: the empty message, until rows show.
        let k1 = k.clone();
        look::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::BODY, MUTED, "Frequencies", move |w| if w.read(shown).is_empty() { EMPTY.into() } else { "".into() });
        list(w, col, &cx, shown);
        // The status line (F5), announced politely (F62 changed): a refused query's reason first.
        let st = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, INK), move |w| {
            let msg = w.get(k1.status);
            match form::rows_refusal(w, k1.sub) {
                Some(reason) => format!("Could not read frequencies: {}", plain(&reason)).into(),
                None => msg,
            }
        });
        w.semantics(st, Semantics { role: Role::Label, name: Some("status".into()), live: Some(Live::Polite), ..Default::default() });
    })
}

/// The header (F2–F3): the title, the creation controls, and the filter.
fn header(w: &mut World, col: NodeIdx, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let row = look::row(w, col, 8.0);
    let title = w.label(row, LayoutStyle::default(), look::text(18.0, INK), "Frequency");
    w.semantics(title, Semantics { role: Role::Label, name: Some("Frequency".into()), ..Default::default() });
    let controls = look::row(w, row, 6.0);
    let c = cx.clone();
    w.effect(move |w| {
        let drafting = w.get(c.k.drafting);
        let _ = w.get(c.k.loaded);
        let c = c.clone();
        w.untrack(|w| {
            if drafting {
                let existing = c.k.base.borrow().get("uid").is_some_and(|u| !u.is_null());
                let c2 = c.clone();
                look::button(w, controls, if existing { look::tr(look::Tr::Save) } else { "Create" }, move |w| save(w, &c2));
                let k3 = c.k.clone();
                // F28: the draft closes unsaved.
                look::button(w, controls, look::tr(look::Tr::Cancel), move |w| {
                    w.set(k3.drafting, false);
                    say(w, &k3, "");
                });
            } else {
                let k2 = c.k.clone();
                let plus = look::button(w, controls, "+", move |w| {
                    let draft = new_draft(k2.clock.now_ms());
                    k2.load(w, &draft, None);
                    w.set(k2.drafting, true);
                    say(w, &k2, "");
                });
                w.semantics(plus, Semantics { role: Role::Button, name: Some("New frequency".into()), ..Default::default() });
                look::tip(w, plus, "New frequency", false);
            }
        });
    });
    w.node(row, NodeKind::Box, LayoutStyle::default().w(Sizing::Fill(1.0)), Visual::NONE);
    w.label(row, LayoutStyle::default(), look::text(look::BODY, MUTED), "⌕");
    let initial = k.filter_text.borrow().clone();
    let filter = look::input(w, row, LayoutStyle::default().w(Sizing::Fixed(230.0)).pad(4.0), "Filter frequencies", &initial, MAX_FILTER_CHARS);
    let k2 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(filter).map(|(t, _)| t).unwrap_or_default();
        w.untrack(|w| w.set(k2.filter, t.clone()));
        *k2.filter_text.borrow_mut() = t;
    });
}

/// The draft's form (F26, F40–F43): it has no buttons of its own (F3).
fn draft_form(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let (existing, editable, zone) = {
        let base = k.base.borrow();
        (base.get("uid").is_some_and(|u| !u.is_null()), base.get("cadence_editable") != Some(&J::Bool(false)), base.get("zone").and_then(J::as_str).map(str::to_string))
    };
    let col = form::section(w, parent, if existing { "Edit frequency · existing rules keep the same reference" } else { "New frequency" });
    k.texts.input(w, col, NAME, "Name", MAX_FIELD_CHARS);
    k.texts.input(w, col, SLUG, "Slug", MAX_FIELD_CHARS);
    if !editable {
        // F43: a schedule the form cannot express is kept as it is when renaming.
        form::note(w, col, KEPT);
        return;
    }
    k.texts.input(w, col, INTERVAL, EVERY, MAX_FIELD_CHARS);
    w.label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, MUTED), MOVE);
    let row = look::row(w, col, 6.0);
    let days = k.days;
    for (i, (label, _)) in DAYS.into_iter().enumerate() {
        // F35 changed: a chosen day says so (a pressed toggle) and is marked.
        let b = look::button(w, row, label, move |w| {
            let now = w.peek(days).unwrap_or(0);
            w.set(days, now ^ (1 << i));
        });
        w.effect(move |w| {
            let on = w.get(days) & (1 << i) != 0;
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.into()), checked: Some(on), ..Default::default() });
            w.set_visual(b, if on { Visual { fill: look::SELECTED, radius: 3.0, ..Visual::NONE } } else { Visual::NONE });
        });
    }
    let caption = match zone {
        Some(zone) => format!("Next date · {zone} local time"),
        None => "Next date · date and time with offset".to_string(),
    };
    k.texts.input(w, col, DATE, &caption, MAX_FIELD_CHARS);
    // F46: while "Next date" still holds the date it was given and the frequency's revision is
    // unchanged, it follows the scheduler; a date the user typed is never overwritten.
    let Some(id) = k.editing.get() else { return };
    let c = cx.clone();
    w.effect(move |w| {
        let r = form::row(w, &c.fields, id);
        let Some(now) = r.data.get("edit_date").and_then(J::as_str).map(str::to_string) else { return };
        let k = c.k.clone();
        w.untrack(|w| {
            let given = k.base.borrow().get("original_fields").and_then(|f| f.get(3)).and_then(J::as_str).map(str::to_string);
            let same_revision = k.base.borrow().get("revision").and_then(J::as_i64) == Some(r.revision);
            if !same_revision || given.as_deref() != Some(&*k.texts.get(DATE)) || given.as_deref() == Some(now.as_str()) {
                return;
            }
            if let Some(f) = k.base.borrow_mut().get_mut("original_fields").and_then(|f| f.get_mut(3)) {
                *f = J::String(now.clone());
            }
            k.texts.set(w, DATE, &now);
        });
    });
}

/// "Create" or "Save" (F30, F48–F50 changed): the draft goes as it is; its receipt closes it, or
/// brings the reason.
fn save(w: &mut World, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let draft = k.draft(w);
    let slug: Arc<str> = k.texts.trimmed(SLUG).trim_start_matches('@').into();
    let id = w.action(k.editing.get(), &LifeAction::change(SAVE, draft.clone()).json());
    say(w, k, look::tr(look::Tr::Saving));
    let c = cx.clone();
    w.on_receipt(id, move |w, result| {
        let k = &c.k;
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => {
                // F49: a draft edited during the save stays open.
                if w.peek(k.drafting).unwrap_or(false) && k.draft(w) == draft {
                    w.set(k.drafting, false);
                }
                say(w, k, "");
                w.report_operation(k.item.get(), OP_SAVE);
                w.emit(c.scope, c.saved, Rc::new(slug));
            }
            Err(reason) => say(w, k, plain(&reason)),
        }
    });
}

/// The delete question (F52–F55).
fn question(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>, id: RecordId) {
    let k = &cx.k;
    let name = w.untrack(|w| form::row(w, &cx.fields, id)).name;
    let row = look::row(w, parent, 8.0);
    look::label(w, row, look::BODY, INK, &if name.is_empty() { QUESTION.to_string() } else { format!("{name}: {QUESTION}") });
    let k1 = k.clone();
    look::button(w, row, "Confirm delete", move |w| {
        // F54 changed: the row goes at once and comes back with the reason on a refusal.
        let mut h = (*w.peek(k1.hidden).unwrap_or_default()).clone();
        h.push(id);
        w.set(k1.hidden, Rc::new(h));
        w.set(k1.asking, None);
        say(w, &k1, look::tr(look::Tr::Saving));
        let action = w.action(Some(id), &LifeAction::change(DELETE, json!({})).json());
        let k = k1.clone();
        w.on_receipt(action, move |w, result| {
            if !w.rt_ref().signal_alive(k.status.id) {
                return;
            }
            match result {
                Ok(()) => say(w, &k, "Frequency deleted"),
                Err(reason) => {
                    let mut h = (*w.peek(k.hidden).unwrap_or_default()).clone();
                    h.retain(|r| *r != id);
                    w.set(k.hidden, Rc::new(h));
                    // F55: the question is left open.
                    w.set(k.asking, Some(id));
                    say(w, &k, plain(&reason));
                }
            }
        });
    });
    let k2 = k.clone();
    look::button(w, row, "Keep frequency", move |w| w.set(k2.asking, None));
}

/// The list (F14–F22, F24 changed): one continuous list; only the rows in view exist.
fn list(w: &mut World, col: NodeIdx, cx: &Rc<Ctx>, shown: lince_content::reactive::Memo<Rc<Vec<RecordId>>>) {
    let c0 = cx.clone();
    let build: lince_content::list::RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let c = c0.clone();
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H)).pad(2.0), Visual::NONE);
        let id = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(shown).get(i).copied()
        });
        w.effect(move |w| {
            let Some(id) = w.read(id) else { return };
            // The row's own cells: another frequency's change makes nothing here again (F9).
            let r = form::row(w, &c.fields, id);
            let active = match c.fields.quantity.map(|f| w.cell(id, f)) {
                Some(Value::Float(q)) => q != 0.0,
                Some(Value::Int(q)) => q != 0,
                Some(Value::Text(t)) => t.trim().parse::<f64>().is_ok_and(|q| q != 0.0),
                _ => false,
            };
            let c = c.clone();
            w.untrack(|w| frequency_row(w, row, &c, &r, active));
        });
        w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
        row
    });
    let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: look::SURFACE, radius: 4.0, ..Visual::NONE }, lince_content::list::ListDef { count: 0, row_h: ROW_H, estimate: None }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("frequencies".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.read(shown).len() as u32;
        w.set_list_count(list, n);
    });
}

/// One frequency (F14–F16): its circle, name and slug, "Edit" and "Delete", then its schedule and
/// the countdown to its next beat.
fn frequency_row(w: &mut World, row: NodeIdx, cx: &Rc<Ctx>, r: &form::Row, active: bool) {
    let k = &cx.k;
    let id = r.id;
    let line = w.node(row, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0).align(Align::Start, Align::Centre), Visual::NONE);
    // F15 changed: the circle says what it means.
    let circle = w.node(line, NodeKind::Box, LayoutStyle::default().fixed(17.0, 17.0), Visual { fill: if active { ACCENT } else { look::SURFACE }, border: 1.5, border_colour: ACCENT, radius: 8.5, shadow: None });
    let state = if active { "Active" } else { "Inactive · quantity 0" };
    w.semantics(circle, Semantics { role: Role::Image, name: Some(state.into()), ..Default::default() });
    look::tip(w, circle, state, false);
    let title = if r.slug.is_empty() { r.name.to_string() } else { format!("{} @{}", r.name, r.slug) };
    let name = w.label(line, LayoutStyle::default().w(Sizing::Fill(1.0)).clip(), look::text(17.0, INK), &title);
    w.semantics(name, Semantics { role: Role::Label, name: Some(title.as_str().into()), ..Default::default() });
    let (k1, data) = (k.clone(), r.data.clone());
    let edit = look::button(w, line, "✎", move |w| {
        // F27: one draft at a time.
        if w.peek(k1.drafting).unwrap_or(false) {
            return say(w, &k1, ONE_DRAFT);
        }
        let Some(mut draft) = data.get("edit").filter(|e| e.is_object()).cloned() else { return say(w, &k1, "This frequency cannot be edited here") };
        // The calendar's zone names its "Next date" (F42).
        draft["zone"] = data.get("zone").cloned().unwrap_or(J::Null);
        k1.load(w, &draft, Some(id));
        w.set(k1.drafting, true);
        say(w, &k1, "");
    });
    w.semantics(edit, Semantics { role: Role::Button, name: Some(format!("Edit {}", r.name).into()), ..Default::default() });
    look::tip(w, edit, look::tr(look::Tr::Edit), false);
    let k2 = k.clone();
    let del = look::button(w, line, "🗑", move |w| w.set(k2.asking, Some(id)));
    w.semantics(del, Semantics { role: Role::Button, name: Some(format!("Delete {}", r.name).into()), ..Default::default() });
    look::tip(w, del, look::tr(look::Tr::Delete), false);
    // F21 changed: the countdown reads the shared second only while this row exists and has a
    // beat; a row without one never ticks.
    let (k3, data) = (k.clone(), r.data.clone());
    let ticking = form::jint(&data, "next_at_ms").is_some() && data.get("next").is_some_and(J::is_string);
    look::value_label(w, row, LayoutStyle::default().w(Sizing::Fill(1.0)), 13.0, MUTED, &format!("Schedule of {}", r.name), move |w| {
        let now = if ticking { k3.clock.second(w) * civil::SECOND } else { 0 };
        details(&data, now).into()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_its_schedule_and_the_time_to_its_next_beat() {
        let d = json!({"schedule": "Every 1 week + 2 days", "next_at_ms": 93_784_000, "next": "1970-01-02 02:03:04.000 +00:00"});
        assert_eq!(details(&d, 0), "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · 1d 02h 03m 04s", "F16, F20");
        assert_eq!(details(&d, 93_783_001), "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · 0d 00h 00m 01s", "rounded up to whole seconds");
        assert_eq!(details(&d, 93_784_000), "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · Due now", "F22");
        assert_eq!(details(&json!({"schedule": "Every $period"}), 0), "Every $period | Next: No scheduled beat");
        assert_eq!(details(&json!({"schedule": "Every 1 day", "next_at_ms": i64::MAX}), 0), "Every 1 day | Next: Date unavailable");
    }

    #[test]
    fn the_filter_matches_slug_name_and_status() {
        assert!(matches("  WEEK ", "weekly", "Weekly review", "active"));
        assert!(matches("paused", "weekly", "Weekly review", "paused"), "F17: the status is never shown, but the filter matches it");
        assert!(matches("y w", "weekly", "Weekly review", "active") && !matches("monthly", "weekly", "Weekly review", "active"));
        assert!(matches("", "", "", ""));
    }

    #[test]
    fn a_new_draft_is_one_minute_from_now() {
        let d = new_draft(1_795_773_600_123);
        assert_eq!(d["fields"], json!(["", "", "1 minute", "2026-11-27T10:00:00.123Z"]), "F26");
        assert_eq!(utc_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!((d["cadence_editable"].as_bool(), d["uid"].is_null()), (Some(true), true));
    }
}
