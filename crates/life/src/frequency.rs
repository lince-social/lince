//! The Frequency Castle (parity F): the Cell's shared frequencies — the named recurring clocks that
//! rules, Signals, Programs, habits and the Calendar read — each with its schedule and a countdown
//! to its next beat, as the scheduler armed it. A simple form creates one ("every N units",
//! optionally moving forward to chosen weekdays, from a starting date), edits the cadence of the
//! schedules it can express, renames the others, and a frequency nothing uses is deleted after a
//! question.
//!
//! It looks and behaves as the old castle did: the title, the creation controls and the filter on
//! one line; below them one scrolling column with the draft's form first and the list after it,
//! in pages of [`PAGE_SIZE`]; each frequency a block of its heading (circle, name, slug, Edit,
//! Delete) and its schedule line, the delete question opening inside the block; the status line
//! under everything, only while it says something.
//!
//! On the new core: one live list ([`FREQUENCIES`]) paused while the castle is not shown (F12
//! changed); a row's countdown reads the shared second only while the row exists and has a beat
//! (F21 changed); a page's blocks are kept by frequency, so a change of one frequency rebuilds its
//! block only; a save and a deletion are changes answered by their own receipts (F48); refusals
//! show their plain reason (F50 changed). What the form's texts mean is the Cell's to say: the
//! draft travels as it is and the Program builds the definition from it.

use crate::actions::LifeAction;
use crate::civil;
use crate::clock::Clock;
use crate::form::{self, Texts, plain};
use lince_content::bus::{RecordId, SubId, Value};
use lince_content::reactive::{EventName, Host, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, INK};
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
/// what the component does not edit is passed back as given.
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

const DAYS: [(&str, &str); 7] = [
    ("Mon", "monday"),
    ("Tue", "tuesday"),
    ("Wed", "wednesday"),
    ("Thu", "thursday"),
    ("Fri", "friday"),
    ("Sat", "saturday"),
    ("Sun", "sunday"),
];
const EMPTY: &str = "No frequencies found. Use + to create one.";
const ONE_DRAFT: &str = "Save or cancel this draft first";
const KEPT: &str = "This calendar or parameter-based schedule is kept unchanged when renaming.";
const QUESTION: &str =
    "Delete this frequency? Frequencies used by rules, Signals, or Programs cannot be deleted.";
const EVERY: &str = "Every · e.g. 1 month + 1 day or 1 day + 10s + 100ms";
const MOVE: &str = "Then move forward to · no selection means any weekday";
/// The form's texts.
const NAME: usize = 0;
const SLUG: usize = 1;
const INTERVAL: usize = 2;
const DATE: usize = 3;
/// The editors' text size: the one-line editor's 16 px under 13 px captions (the old castle's
/// were the multi-line editor's 22 px, a known old bug: the owner's choice of 2 December 2026).
const EDITOR: f32 = look::INPUT;
/// Frequencies on one page of the list (F24).
pub const PAGE_SIZE: usize = 20;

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
    format!(
        "{y:04}-{mo:02}-{d:02}T{}.{:03}Z",
        civil::hh_mm_ss(ms, 0),
        ms.rem_euclid(1000)
    )
}

/// The time left until a beat (F20): "1d 02h 03m 04s", rounded up to whole seconds, or "Due now".
pub fn time_left(next_at_ms: i64, now_ms: i64) -> String {
    let s = next_at_ms.saturating_sub(now_ms).max(0).saturating_add(999) / 1000;
    if s == 0 {
        "Due now".into()
    } else {
        format!(
            "{}d {:02}h {:02}m {:02}s",
            s / 86_400,
            s / 3_600 % 24,
            s / 60 % 60,
            s % 60
        )
    }
}

/// A row's second line (F16, F20): "{schedule} | Next: {next}".
pub fn details(data: &J, now_ms: i64) -> String {
    let next = match (
        form::jint(data, "next_at_ms"),
        data.get("next").and_then(J::as_str),
    ) {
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
    f.is_empty()
        || format!("{slug} {name} {status}")
            .to_lowercase()
            .contains(&f)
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
    /// The page of the list shown, from 0 (F24); the filter's change goes back to the first.
    page: Signal<usize>,
    status: Signal<Arc<str>>,
}

impl Kept {
    /// Puts `draft` in the form.
    fn load(&self, w: &mut World, draft: &J, editing: Option<RecordId>) {
        *self.base.borrow_mut() = draft.clone();
        self.editing.set(editing);
        let field = |i: usize| {
            draft
                .get("fields")
                .and_then(|f| f.get(i))
                .and_then(J::as_str)
                .unwrap_or("")
                .to_string()
        };
        self.texts
            .set_all(w, &[&field(1), &field(0), &field(2), &field(3)]);
        let chosen = form::jlist(draft, "weekdays");
        let bits = DAYS
            .iter()
            .enumerate()
            .filter(|(_, d)| chosen.iter().any(|c| c.as_str() == Some(d.1)))
            .fold(0u8, |b, (i, _)| b | (1 << i));
        w.set(self.days, bits);
        let n = w.peek(self.loaded).unwrap_or(0);
        w.set(self.loaded, n.wrapping_add(1));
    }

    /// The draft as the form holds it now.
    fn draft(&self, w: &World) -> J {
        let mut d = self.base.borrow().clone();
        let bits = w.peek(self.days).unwrap_or(0);
        let days: Vec<&str> = DAYS
            .iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .map(|(_, d)| d.1)
            .collect();
        if let Some(o) = d.as_object_mut() {
            o.insert(
                "fields".into(),
                json!([
                    &*self.texts.get(SLUG),
                    &*self.texts.get(NAME),
                    &*self.texts.get(INTERVAL),
                    &*self.texts.get(DATE)
                ]),
            );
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
        f.debug_struct("frequency::Store")
            .field("items", &self.kept.items())
            .finish()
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
                page: w.signal(0),
                status: w.signal(Arc::<str>::from("")),
            };
            if let Some(draft) = def
                .draft
                .as_deref()
                .and_then(|d| serde_json::from_str::<J>(d).ok())
                .filter(|d| d.get("fields").is_some_and(J::is_array))
            {
                k.load(w, &draft, None);
                w.set(k.drafting, true);
            }
            k
        })
    }

    /// The settings to save (F56).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<FrequencyDef> {
        let k = self.kept.get(w, item)?;
        let draft = w
            .peek(k.drafting)
            .unwrap_or(false)
            .then(|| Arc::<str>::from(k.draft(w).to_string()))
            .filter(|d| d.len() <= MAX_DRAFT_BYTES);
        Some(FrequencyDef {
            sub: k.sub,
            filter: w.peek(k.filter)?,
            draft,
        })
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
        let cx = Rc::new(Ctx {
            k: k.clone(),
            scope: w.current_scope(),
            saved: w.rt.event_name(SAVED),
            fields: form::RowFields::of(w),
        });
        let c = cx.clone();
        let shown = w.memo(move |w| {
            let filter = w.get(c.k.filter);
            let ids = form::row_ids(w, c.k.sub);
            Rc::new(
                ids.into_iter()
                    .filter(|id| {
                        let r = form::row(w, &c.fields, *id);
                        matches(&filter, &r.slug, &r.name, form::jstr(&r.data, "status"))
                    })
                    .collect::<Vec<RecordId>>(),
            )
        });
        let k0 = k.clone();
        let paged = w.memo(move |w| {
            let all = w.read(shown);
            let pages = all.len().div_ceil(PAGE_SIZE).max(1);
            let page = w.get(k0.page).min(pages - 1);
            Paged {
                page,
                pages,
                count: all.len(),
                ids: all
                    .iter()
                    .skip(page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                    .copied()
                    .collect(),
            }
        });
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .clip(),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        look::block_input(w, frame);
        let col = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0),
            Visual::NONE,
        );
        header(w, col, &cx);
        let scroll = w.node(
            col,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0)
                .scroll_y(),
            Visual::NONE,
        );
        let c = cx.clone();
        form::part(
            w,
            scroll,
            8.0,
            {
                let k = k.clone();
                move |w| w.get(k.drafting).then(|| w.get(k.loaded))
            },
            move |w, slot, _| draft_form(w, slot, &c),
        );
        list(w, scroll, &cx, paged);
        let k1 = k.clone();
        let message = w.memo(move |w| {
            let msg = w.get(k1.status);
            match form::rows_refusal(w, k1.sub) {
                Some(reason) => {
                    Arc::<str>::from(format!("Could not read frequencies: {}", plain(&reason)))
                }
                None => msg,
            }
        });
        form::part(
            w,
            frame,
            0.0,
            move |w| Some(w.read(message)).filter(|m| !m.is_empty()),
            |w, slot, msg| {
                let line = w.node(
                    slot,
                    NodeKind::Box,
                    LayoutStyle {
                        padding: [0.0, 8.0, 0.0, 0.0],
                        ..LayoutStyle::column().w(Sizing::Fill(1.0))
                    },
                    Visual::NONE,
                );
                let st = w.label(
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(look::STATUS, INK),
                    &msg,
                );
                w.semantics(
                    st,
                    Semantics {
                        role: Role::Label,
                        name: Some("status".into()),
                        live: Some(Live::Polite),
                        ..Default::default()
                    },
                );
            },
        );
    })
}

/// One page of the list.
#[derive(Clone, Debug, PartialEq)]
struct Paged {
    page: usize,
    pages: usize,
    /// Frequencies the filter keeps, on every page.
    count: usize,
    ids: Vec<RecordId>,
}

/// A button of the castle (the old castle's: a bordered box, its title in the body size).
fn button(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let l = LayoutStyle {
        padding: [8.0, 4.0, 8.0, 4.0],
        min: [0.0, 30.0],
        ..LayoutStyle::row()
    };
    look::boxed_button(w, parent, l, title, f)
}

/// An icon button of the castle (the old castle's: `size` px square, the icon in Ink, outlined by
/// a 1 px accent line, the old square buttons' outline), named `name` and telling `tip`.
fn icon(
    w: &mut World,
    parent: NodeIdx,
    which: Icon,
    size: f32,
    name: &str,
    tip: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let outer = size + 2.0 * look::LINE;
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(outer, outer)
            .align(Align::Centre, Align::Centre),
        Visual {
            border: look::LINE,
            border_colour: look::ACCENT,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
    icon::glyph(w, b, which, size, INK);
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, tip, false);
    b
}

/// A caption above a field of the form, then the field, at the form's gap.
fn field(w: &mut World, parent: NodeIdx, texts: &Rc<Texts>, i: usize, caption: &str) {
    w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, INK),
        caption,
    );
    let f = editor(
        w,
        parent,
        Sizing::Fill(1.0),
        caption,
        &texts.get(i),
        MAX_FIELD_CHARS,
    );
    texts.bind(w, f, i);
}

/// One of the castle's editors (the old castle's: the editor's frame, no padding, its text in the
/// editors' large size, 36 high inside its line), named `name`.
fn editor(
    w: &mut World,
    parent: NodeIdx,
    width: Sizing,
    name: &str,
    initial: &str,
    max_chars: usize,
) -> NodeIdx {
    let l = LayoutStyle::default().w(width);
    let f = w.field(
        parent,
        l,
        look::field_visual(),
        look::text(EDITOR, INK),
        FieldBinding::Local,
        false,
    );
    form::editor_height(w, f, l, 36.0, false);
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    if !initial.is_empty() {
        w.set_field_text(f, initial);
    }
    f
}

/// The header (F2–F3): the title, the creation controls, and the filter at the right.
fn header(w: &mut World, col: NodeIdx, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let row = look::row(w, col, 6.0);
    let title = w.label(
        row,
        LayoutStyle::default(),
        look::text(22.0, INK),
        "Frequency",
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Frequency".into()),
            ..Default::default()
        },
    );
    let controls = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let c = cx.clone();
    w.effect(move |w| {
        let drafting = w.get(c.k.drafting);
        let _ = w.get(c.k.loaded);
        let c = c.clone();
        w.untrack(|w| {
            if drafting {
                let existing = c.k.base.borrow().get("uid").is_some_and(|u| !u.is_null());
                let c2 = c.clone();
                button(
                    w,
                    controls,
                    if existing {
                        look::tr(look::Tr::Save)
                    } else {
                        "Create"
                    },
                    move |w| save(w, &c2),
                );
                let k3 = c.k.clone();
                button(w, controls, look::tr(look::Tr::Cancel), move |w| {
                    w.set(k3.drafting, false)
                });
            } else {
                let k2 = c.k.clone();
                icon(
                    w,
                    controls,
                    Icon::Plus,
                    22.0,
                    "New frequency",
                    "New frequency",
                    move |w| {
                        let draft = new_draft(k2.clock.now_ms());
                        k2.load(w, &draft, None);
                        w.set(k2.drafting, true);
                    },
                );
            }
        });
    });
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let search = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(w, search, Icon::Search, 17.0, INK);
    let initial = k.filter_text.borrow().clone();
    let filter = editor(
        w,
        search,
        Sizing::Fixed(230.0),
        "Filter frequencies",
        &initial,
        MAX_FILTER_CHARS,
    );
    let k2 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(filter).map(|(t, _)| t).unwrap_or_default();
        w.untrack(|w| {
            if w.peek(k2.filter).as_deref() != Some(&*t) {
                w.set(k2.filter, t.clone());
                w.set(k2.page, 0);
            }
        });
        *k2.filter_text.borrow_mut() = t;
    });
}

/// The draft's form (F26, F40–F43): it has no buttons of its own (F3).
fn draft_form(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let (existing, editable, zone) = {
        let base = k.base.borrow();
        (
            base.get("uid").is_some_and(|u| !u.is_null()),
            base.get("cadence_editable") != Some(&J::Bool(false)),
            base.get("zone").and_then(J::as_str).map(str::to_string),
        )
    };
    let col = parent;
    let title = if existing {
        "Edit frequency · existing rules keep the same reference"
    } else {
        "New frequency"
    };
    crate::form::title(w, col, title);
    field(w, col, &k.texts, NAME, "Name");
    field(w, col, &k.texts, SLUG, "Slug");
    if !editable {
        look::paragraph(w, col, look::STATUS, INK, KEPT);
        return;
    }
    field(w, col, &k.texts, INTERVAL, EVERY);
    look::label(w, col, look::SMALL, INK, MOVE);
    let row = look::row(w, col, 6.0);
    let days = k.days;
    for (i, (label, _)) in DAYS.into_iter().enumerate() {
        let b = button(w, row, label, move |w| {
            let now = w.peek(days).unwrap_or(0);
            w.set(days, now ^ (1 << i));
        });
        let caption = w.rows.children(b).next();
        w.effect(move |w| {
            let on = w.get(days) & (1 << i) != 0;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    checked: Some(on),
                    ..Default::default()
                },
            );
            if let Some(t) = caption {
                w.set_text(
                    t,
                    if on {
                        format!("[{label}]").into()
                    } else {
                        label.into()
                    },
                );
            }
        });
    }
    let caption = match zone {
        Some(zone) => format!("Next date · {zone} local time"),
        None => "Next date · date and time with offset".to_string(),
    };
    field(w, col, &k.texts, DATE, &caption);
    let Some(id) = k.editing.get() else { return };
    let c = cx.clone();
    w.effect(move |w| {
        let r = form::row(w, &c.fields, id);
        let Some(now) = r
            .data
            .get("edit_date")
            .and_then(J::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let k = c.k.clone();
        w.untrack(|w| {
            let given = k
                .base
                .borrow()
                .get("original_fields")
                .and_then(|f| f.get(3))
                .and_then(J::as_str)
                .map(str::to_string);
            let same_revision =
                k.base.borrow().get("revision").and_then(J::as_i64) == Some(r.revision);
            if !same_revision
                || given.as_deref() != Some(&*k.texts.get(DATE))
                || given.as_deref() == Some(now.as_str())
            {
                return;
            }
            if let Some(f) = k
                .base
                .borrow_mut()
                .get_mut("original_fields")
                .and_then(|f| f.get_mut(3))
            {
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
    let id = w.action(
        k.editing.get(),
        &LifeAction::change(SAVE, draft.clone()).json(),
    );
    say(w, k, look::tr(look::Tr::Saving));
    let c = cx.clone();
    w.on_receipt(id, move |w, result| {
        let k = &c.k;
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => {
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

/// The list (F14–F24): the page's frequencies, each kept by its Record (a frequency that stays
/// keeps its block, moved, not rebuilt); under them the empty message (F6) or the pages.
fn list(w: &mut World, scroll: NodeIdx, cx: &Rc<Ctx>, paged: Memo<Paged>) {
    let col = look::column(w, scroll, 0.0);
    w.semantics(
        col,
        Semantics {
            role: Role::List,
            name: Some("frequencies".into()),
            ..Default::default()
        },
    );
    let blocks = look::column(w, col, 8.0);
    let c = cx.clone();
    look::keyed(
        w,
        blocks,
        move |w| w.read(paged).ids,
        move |w, parent, id| block(w, parent, &c, *id),
    );
    let c = cx.clone();
    form::part(
        w,
        col,
        0.0,
        move |w| {
            let p = w.read(paged);
            Some(if p.count == 0 {
                Tail::Empty
            } else if p.pages > 1 {
                Tail::Pages(p.page, p.pages)
            } else {
                Tail::Nothing
            })
        },
        move |w, slot, tail| match tail {
            Tail::Empty => {
                look::label(w, slot, look::BODY, INK, EMPTY);
            }
            Tail::Pages(page, pages) => {
                let row = w.node(
                    slot,
                    NodeKind::Box,
                    LayoutStyle {
                        padding: [0.0, 8.0, 0.0, 0.0],
                        ..LayoutStyle::row()
                            .w(Sizing::Fill(1.0))
                            .gap(6.0)
                            .align(Align::Start, Align::Centre)
                    },
                    Visual::NONE,
                );
                let k = c.k.clone();
                if page > 0 {
                    let k = k.clone();
                    button(w, row, "Previous", move |w| w.set(k.page, page - 1));
                }
                look::label(w, row, look::SMALL, INK, &format!("Page {} / {pages}", page + 1));
                if page + 1 < pages {
                    button(w, row, "Next", move |w| w.set(k.page, page + 1));
                }
            }
            Tail::Nothing => {}
        },
    );
}

/// What follows the page's frequencies.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tail {
    Empty,
    /// The page shown and the pages.
    Pages(usize, usize),
    Nothing,
}

/// One frequency's block (F14–F16, F52): made again when its own cells change or the delete
/// question opens or closes on it; another frequency's change makes nothing here again (F9).
fn block(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>, id: RecordId) -> NodeIdx {
    let b = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    w.semantics(
        b,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let asking = cx.k.asking;
    let deleting = w.memo(move |w| w.get(asking) == Some(id));
    let c = cx.clone();
    w.effect(move |w| {
        let r = form::row(w, &c.fields, id);
        let active = match c.fields.quantity.map(|f| w.cell(id, f)) {
            Some(Value::Float(q)) => q != 0.0,
            Some(Value::Int(q)) => q != 0,
            Some(Value::Text(t)) => t.trim().parse::<f64>().is_ok_and(|q| q != 0.0),
            _ => false,
        };
        let deleting = w.read(deleting);
        let c = c.clone();
        w.untrack(|w| frequency_row(w, b, &c, &r, active, deleting));
    });
    b
}

/// One frequency (F14–F16): its circle, name, slug, "Edit" and "Delete" on one line, then its
/// schedule and the countdown to its next beat; under them, while it is asked, the delete
/// question (F52).
fn frequency_row(
    w: &mut World,
    b: NodeIdx,
    cx: &Rc<Ctx>,
    r: &form::Row,
    active: bool,
    deleting: bool,
) {
    let k = &cx.k;
    let id = r.id;
    let line = w.node(
        b,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(6.0)
            .align(Align::Start, Align::Centre)
            .clip(),
        Visual::NONE,
    );
    let circle = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::default().fixed(17.0, 17.0),
        Visual {
            fill: if active { INK } else { Visual::NONE.fill },
            border: 1.5,
            border_colour: INK,
            radius: 8.5,
            shadow: None,
        },
    );
    let state = if active {
        "Active"
    } else {
        "Inactive · quantity 0"
    };
    w.semantics(
        circle,
        Semantics {
            role: Role::Image,
            name: Some(state.into()),
            ..Default::default()
        },
    );
    look::tip(w, circle, state, false);
    let title = format!("{} @{}", r.name, r.slug);
    let name = w.label(
        line,
        LayoutStyle::default().clip(),
        look::text(17.0, INK),
        &r.name,
    );
    w.semantics(
        name,
        Semantics {
            role: Role::Label,
            name: Some(title.as_str().into()),
            ..Default::default()
        },
    );
    w.label(
        line,
        LayoutStyle::default().clip(),
        look::text(17.0, INK),
        &format!("@{}", r.slug),
    );
    let (k1, data) = (k.clone(), r.data.clone());
    icon(
        w,
        line,
        Icon::Pencil,
        17.0,
        &format!("Edit {}", r.name),
        look::tr(look::Tr::Edit),
        move |w| {
            if w.peek(k1.drafting).unwrap_or(false) {
                return say(w, &k1, ONE_DRAFT);
            }
            let Some(mut draft) = data.get("edit").filter(|e| e.is_object()).cloned() else {
                return say(w, &k1, "This frequency cannot be edited here");
            };
            draft["zone"] = data.get("zone").cloned().unwrap_or(J::Null);
            k1.load(w, &draft, Some(id));
            w.set(k1.drafting, true);
        },
    );
    let k2 = k.clone();
    icon(
        w,
        line,
        Icon::Delete,
        17.0,
        &format!("Delete {}", r.name),
        look::tr(look::Tr::Delete),
        move |w| w.set(k2.asking, Some(id)),
    );
    let (k3, data) = (k.clone(), r.data.clone());
    let ticking =
        form::jint(&data, "next_at_ms").is_some() && data.get("next").is_some_and(J::is_string);
    look::value_label(
        w,
        b,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        13.0,
        INK,
        &format!("Schedule of {}", r.name),
        move |w| {
            let now = if ticking {
                k3.clock.second(w) * civil::SECOND
            } else {
                0
            };
            details(&data, now).into()
        },
    );
    if deleting {
        question(w, b, cx, id);
    }
}

/// The delete question inside a frequency's block (F52–F55): it stays open until the deletion's
/// receipt, which closes it, or brings the reason and leaves it open.
fn question(w: &mut World, b: NodeIdx, cx: &Rc<Ctx>, id: RecordId) {
    let k = &cx.k;
    look::paragraph(w, b, look::SMALL, INK, QUESTION);
    let row = look::row(w, b, 6.0);
    let k1 = k.clone();
    button(w, row, "Confirm delete", move |w| {
        if w.peek(k1.asking).flatten() != Some(id) {
            return;
        }
        say(w, &k1, look::tr(look::Tr::Saving));
        let action = w.action(Some(id), &LifeAction::change(DELETE, json!({})).json());
        let k = k1.clone();
        w.on_receipt(action, move |w, result| {
            if !w.rt_ref().signal_alive(k.status.id) {
                return;
            }
            match result {
                Ok(()) => {
                    w.set(k.asking, None);
                    say(w, &k, "Frequency deleted");
                }
                Err(reason) => say(w, &k, plain(&reason)),
            }
        });
    });
    let k2 = k.clone();
    button(w, row, "Keep frequency", move |w| w.set(k2.asking, None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_its_schedule_and_the_time_to_its_next_beat() {
        let d = json!({"schedule": "Every 1 week + 2 days", "next_at_ms": 93_784_000, "next": "1970-01-02 02:03:04.000 +00:00"});
        assert_eq!(
            details(&d, 0),
            "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · 1d 02h 03m 04s",
            "F16, F20"
        );
        assert_eq!(
            details(&d, 93_783_001),
            "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · 0d 00h 00m 01s",
            "rounded up to whole seconds"
        );
        assert_eq!(
            details(&d, 93_784_000),
            "Every 1 week + 2 days | Next: 1970-01-02 02:03:04.000 +00:00 · Due now",
            "F22"
        );
        assert_eq!(
            details(&json!({"schedule": "Every $period"}), 0),
            "Every $period | Next: No scheduled beat"
        );
        assert_eq!(
            details(
                &json!({"schedule": "Every 1 day", "next_at_ms": i64::MAX}),
                0
            ),
            "Every 1 day | Next: Date unavailable"
        );
    }

    #[test]
    fn the_filter_matches_slug_name_and_status() {
        assert!(matches("  WEEK ", "weekly", "Weekly review", "active"));
        assert!(
            matches("paused", "weekly", "Weekly review", "paused"),
            "F17: the status is never shown, but the filter matches it"
        );
        assert!(
            matches("y w", "weekly", "Weekly review", "active")
                && !matches("monthly", "weekly", "Weekly review", "active")
        );
        assert!(matches("", "", "", ""));
    }

    #[test]
    fn a_new_draft_is_one_minute_from_now() {
        let d = new_draft(1_795_773_600_123);
        assert_eq!(
            d["fields"],
            json!(["", "", "1 minute", "2026-11-27T10:00:00.123Z"]),
            "F26"
        );
        assert_eq!(utc_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            (d["cadence_editable"].as_bool(), d["uid"].is_null()),
            (Some(true), true)
        );
    }
}
