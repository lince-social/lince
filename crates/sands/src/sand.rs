//! The Sand: a Square — empty space on the canvas, or a button that sends
//! its event — with the text areas inside it. A Plain text Sand is a Square with one static
//! area, an Editable text Sand one with an editable area; the text page of the edit panel adds
//! more, each at its own place.
//!
//! **A Square drives others by named events** (`PORTING.md` §6), with plain payloads, so a
//! composition hears and sends the same ones:
//!
//! | Event | Payload | Sent when |
//! | --- | --- | --- |
//! | the Square's own event (its setting) | its name | it is clicked |
//! | [`TOGGLE_SQUARE`] | the name of the Squares to show or hide | a Square that toggles another is clicked; anything may send it |
//! | [`SQUARE_SHOWN`], [`SQUARE_HIDDEN`] | the Square's name | a Square was toggled |
//! | [`HOVERED_ON`], [`HOVERED_OFF`] | the Square's name | the pointer enters or leaves a Square that sends hover events |
//!
//! A Square hears [`TOGGLE_SQUARE`] from the moment it is declared, built or not, so one that was
//! never in view is toggled too. Whether it is shown is runtime state, as every element's is.
//!
//! **What it keeps** — its name, its events, its areas and their text — lives apart from its rows
//! ([`Store`]); the rows are built from it inside one effect, so a change of settings builds them
//! again and typing does not. [`Store::version`] counts every change of what is saved, so the
//! Program reads the settings only when they changed.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Overflow, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{ItemId, Visible};
use lince_content::world::{Builder, FieldBinding, ShellEvent, World};
use lince_controls::look;
use lince_controls::theme::Token;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A Sand's colours: the theme's Sand tokens ("Sand background", "Sand border", "Sand text").
/// References, for styles: Content resolves them against the item's theme — the Sand's own
/// values, its type's, all Sands', the theme's — and again, in place, when it changes.
pub const SAND_FILL: u32 = look::token(Token::SandBackground);
pub const SAND_EDGE: u32 = look::token(Token::SandBorder);
pub const SAND_INK: u32 = look::token(Token::SandInk);
/// Secondary text on a Sand.
pub const SAND_MUTED: u32 = look::mixed(Token::SandInk, Token::SandBackground, 6);
/// A Sand's border thickness and roundness ("Sand border thickness", "Sand roundness"), resolved
/// against the item's theme as the colours are.
pub const SAND_BORDER_WIDTH: f32 = look::length(Token::BorderWidth);
pub const SAND_ROUNDNESS: f32 = look::length(Token::Roundness);

/// The size of a Square and of a text Sand from the store (S1, S20): the "Sand width" and "Sand
/// height" tokens' defaults, 248 × 184, as the old store made every Sand.
pub const SQUARE_SIZE: [f32; 2] = [248.0, 184.0];
pub const TEXT_SAND_SIZE: [f32; 2] = [248.0, 184.0];
/// The size of an editable text Sand made from a drop (the file components' ED8).
pub const DROPPED_TEXT_SIZE: [f32; 2] = [480.0, 360.0];
/// The most text areas a Sand has, and the most characters each holds (S22).
pub const MAX_AREAS: usize = 128;
pub const MAX_CHARS: usize = 4096;
/// The longest name of a Square or of an event.
pub const MAX_NAME_BYTES: usize = 128;
/// The space between the Sand's edge and an area that fills it.
pub const INSET: f32 = 16.0;
/// The text's size.
pub const TEXT_SIZE: f32 = 22.0;
/// The sizes an area's own text size may take.
pub const TEXT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 4.0..=256.0;
/// The least height of a Sand that grows with its text.
pub const MIN_HEIGHT: f32 = 48.0;
/// What a new Plain text and Editable text Sand from the store holds: its kind's name, as the old
/// store put it there.
pub const PLAIN_TEXT: &str = "Plain text";
pub const EDITABLE_TEXT_START: &str = "Editable text";
/// The accessible names (S3, S21, S23).
pub const SQUARE: &str = "Square";
pub const STATIC_TEXT: &str = "Text in Sand";
pub const EDITABLE_TEXT: &str = "Editable text in Sand";

/// Shows or hides every Square named by the payload (`Arc<str>`).
pub const TOGGLE_SQUARE: &str = "toggle-square";
/// A Square was shown, or hidden, by [`TOGGLE_SQUARE`]; the payload is its name (`Arc<str>`).
pub const SQUARE_SHOWN: &str = "square-shown";
pub const SQUARE_HIDDEN: &str = "square-hidden";
/// The pointer entered, or left, a Square that sends hover events; the payload is its name.
pub const HOVERED_ON: &str = "sand-hovered-on";
pub const HOVERED_OFF: &str = "sand-hovered-off";

/// What a text area does with text taller than it (the Sand's setting "Overflow").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextOverflow {
    /// The area keeps its height and scrolls.
    #[default]
    Scroll,
    /// The area, and the Sand with it, is as tall as the text.
    Grow,
}

/// One text area of a Sand.
#[derive(Clone, Debug, PartialEq)]
pub struct TextArea {
    pub editable: bool,
    /// Where it is inside the Sand: x, y, width, height from the Sand's top left corner, in
    /// logical px. `None`: it fills the Sand, [`INSET`] from its edges.
    pub rect: Option<[f32; 4]>,
    /// "Wrap text": lines break at the area's width; off, they keep their length and the area
    /// scrolls sideways.
    pub wrap: bool,
    pub overflow: TextOverflow,
    /// Its text's size, logical px (scaled by the theme's font size as every text is). `None`:
    /// [`TEXT_SIZE`], the size of every area the user makes.
    pub text_size: Option<f32>,
    pub text: Arc<str>,
}

impl TextArea {
    /// A new area that fills the Sand.
    pub fn new(editable: bool, text: &str) -> TextArea {
        TextArea {
            editable,
            rect: None,
            wrap: true,
            overflow: TextOverflow::Scroll,
            text_size: None,
            text: cut(text),
        }
    }

    /// A new area the text page adds at its starting place (S24).
    pub fn placed(editable: bool) -> TextArea {
        TextArea {
            rect: Some([16.0, 16.0, 216.0, 152.0]),
            ..TextArea::new(editable, "")
        }
    }

    /// Whether it can be kept: its place finite and inside 100,000 px, its size at least 1 px,
    /// its text within [`MAX_CHARS`].
    pub fn valid(&self) -> bool {
        self.rect.is_none_or(|[x, y, w, h]| {
            [x, y]
                .iter()
                .all(|v| v.is_finite() && (0.0..=100_000.0).contains(v))
                && [w, h]
                    .iter()
                    .all(|v| v.is_finite() && (1.0..=100_000.0).contains(v))
        }) && self
            .text_size
            .is_none_or(|s| (TEXT_SIZE_RANGE).contains(&s))
            && !(self.text.len() > MAX_CHARS && self.text.chars().count() > MAX_CHARS)
            && !self.text.contains('\0')
    }
}

/// The first [`MAX_CHARS`] characters of `text`.
pub fn cut(text: &str) -> Arc<str> {
    match text.char_indices().nth(MAX_CHARS) {
        Some((at, _)) => Arc::from(&text[..at]),
        None => Arc::from(text),
    }
}

/// A name or an event's name as it is kept: trimmed, at most [`MAX_NAME_BYTES`], no control
/// characters; anything else is no name.
pub fn name(text: &str) -> Arc<str> {
    let t = text.trim();
    if t.len() > MAX_NAME_BYTES || t.chars().any(char::is_control) {
        Arc::from("")
    } else {
        Arc::from(t)
    }
}

/// A Sand's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SandDef {
    /// Its name: what its events carry, and what [`TOGGLE_SQUARE`] names. Empty: it has none, and
    /// nothing toggles it.
    pub name: Arc<str>,
    /// The named event a click sends, with the Square's name. Empty: none.
    pub event: Arc<str>,
    /// The name of the Squares a click shows or hides. Empty: none.
    pub toggles: Arc<str>,
    /// Persistent placement identity. Local links and name broadcasts are exclusive.
    pub local_target: Option<u128>,
    /// Whether the pointer entering and leaving it sends [`HOVERED_ON`] and [`HOVERED_OFF`].
    pub hover: bool,
    pub areas: Vec<TextArea>,
}

impl SandDef {
    /// The store's Square: empty space (S1).
    pub fn square() -> SandDef {
        SandDef::default()
    }

    /// The store's Plain text Sand (S20).
    pub fn plain_text() -> SandDef {
        SandDef {
            areas: vec![TextArea::new(false, PLAIN_TEXT)],
            ..SandDef::default()
        }
    }

    /// The store's Editable text Sand, holding `text` (S21).
    pub fn editable_text(text: &str) -> SandDef {
        SandDef {
            areas: vec![TextArea::new(true, text)],
            ..SandDef::default()
        }
    }

    /// Whether a click does anything: it is a button then.
    pub fn is_button(&self) -> bool {
        !self.event.is_empty() || !self.toggles.is_empty() || self.local_target.is_some()
    }

    /// The settings as they can be kept: names cleaned, areas that cannot be kept left out, at
    /// most [`MAX_AREAS`].
    pub fn cleaned(mut self) -> SandDef {
        self.name = name(&self.name);
        self.event = name(&self.event);
        self.toggles = if self.local_target.is_some() {
            Arc::from("")
        } else {
            name(&self.toggles)
        };
        self.areas.retain(TextArea::valid);
        self.areas.truncate(MAX_AREAS);
        self
    }
}

/// The areas as the saved scene holds them: a JSON array of
/// `{"editable","rect","wrap","overflow","text"}`, with `"size"` for an area with its own text size.
pub fn areas_json(areas: &[TextArea]) -> String {
    let list: Vec<serde_json::Value> = areas
        .iter()
        .map(|a| {
            let mut v = serde_json::json!({
                "editable": a.editable,
                "rect": a.rect.map(|r| r.to_vec()),
                "wrap": a.wrap,
                "overflow": match a.overflow { TextOverflow::Scroll => "scroll", TextOverflow::Grow => "grow" },
                "text": &*a.text,
            });
            if let Some(size) = a.text_size {
                v["size"] = serde_json::json!(size);
            }
            v
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

/// The areas of a saved JSON array: one that does not read, or cannot be kept, is left out; at
/// most [`MAX_AREAS`] come back.
pub fn areas_from_json(json: &str) -> Vec<TextArea> {
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| {
            let rect = match v.get("rect") {
                None | Some(serde_json::Value::Null) => None,
                Some(r) => {
                    let r = r.as_array().filter(|r| r.len() == 4)?;
                    let n = |i: usize| r[i].as_f64().map(|v| v as f32);
                    Some([n(0)?, n(1)?, n(2)?, n(3)?])
                }
            };
            let area = TextArea {
                editable: v
                    .get("editable")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                rect,
                wrap: v
                    .get("wrap")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true),
                overflow: if v.get("overflow").and_then(serde_json::Value::as_str) == Some("grow") {
                    TextOverflow::Grow
                } else {
                    TextOverflow::Scroll
                },
                text_size: v
                    .get("size")
                    .and_then(serde_json::Value::as_f64)
                    .map(|s| s as f32),
                text: Arc::from(
                    v.get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(""),
                ),
            };
            area.valid().then_some(area)
        })
        .take(MAX_AREAS)
        .collect()
}

/// What a Sand keeps apart from its rows.
struct Kept {
    def: Rc<RefCell<SandDef>>,
    /// What "Reset" gives back: the settings it was declared with.
    start: SandDef,
    /// Counts every change of what is saved.
    version: Cell<u64>,
    /// Marked when the rows must be built again (a setting changed, not typing).
    shape: Signal<u32>,
    /// Whether [`TOGGLE_SQUARE`] left it shown.
    shown: Rc<Cell<bool>>,
    /// Edit mode as the Stage confirmed it ([`Store::follow_mode`]).
    edit: Option<Signal<bool>>,
}

impl Kept {
    fn changed(&self) {
        self.version.set(self.version.get().wrapping_add(1));
    }

    /// The text typed into area `index`.
    fn typed(&self, index: usize, text: &Arc<str>) {
        let mut d = self.def.borrow_mut();
        if let Some(a) = d.areas.get_mut(index)
            && a.text != *text
        {
            a.text = text.clone();
            drop(d);
            self.changed();
        }
    }
}

/// The Sands' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
    placed: RefCell<std::collections::BTreeMap<ItemId, (u128, u8)>>,
    inventory: Cell<Option<Signal<u32>>>,
    /// Edit mode, made once in the root scope ([`Store::follow_mode`]).
    edit: Cell<Option<Signal<bool>>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("sand::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

fn send(w: &mut World, item: ItemId, event: &str, payload: &Arc<str>) {
    let (source, name) = (w.kept_scope(item), w.rt.event_name(event));
    w.emit(source, name, Rc::new(payload.clone()));
}

impl Store {
    fn inventory_changed(&self, w: &mut World) {
        if let Some(rev) = self.inventory.get() {
            let next = w.peek(rev).unwrap_or(0).wrapping_add(1);
            w.set(rev, next);
        }
    }
    pub fn watch_inventory(&self, w: &mut World) {
        let rev = self.inventory.get().unwrap_or_else(|| {
            let rev = w.within(w.rt.root(), |w| w.signal(0));
            self.inventory.set(Some(rev));
            rev
        });
        w.get(rev);
    }
    pub fn placed(&self, w: &mut World, item: ItemId, pid: u128, workspace: u8) {
        self.placed.borrow_mut().insert(item, (pid, workspace));
        self.inventory_changed(w);
    }

    pub fn items(&self) -> Vec<ItemId> {
        self.kept.items()
    }

    pub fn watch_settings(&self, w: &mut World, item: ItemId) -> Option<SandDef> {
        let state = self.kept.get(w, item)?;
        w.get(state.shape);
        Some(state.def.borrow().clone())
    }

    pub fn targets(&self, item: ItemId) -> Vec<(ItemId, u128)> {
        let placed = self.placed.borrow();
        let Some((_, workspace)) = placed.get(&item) else {
            return Vec::new();
        };
        placed
            .iter()
            .filter_map(|(&id, (pid, ws))| (id != item && ws == workspace).then_some((id, *pid)))
            .collect()
    }

    pub fn target(&self, item: ItemId, pid: u128) -> Option<ItemId> {
        let placed = self.placed.borrow();
        let (_, ws) = placed.get(&item)?;
        placed
            .iter()
            .find_map(|(&id, (p, other))| (id != item && *p == pid && ws == other).then_some(id))
    }

    /// The kept state of `item`, made from `def` the first time: from then on it hears
    /// [`TOGGLE_SQUARE`], built or not.
    fn keep(&self, w: &mut World, item: ItemId, def: &SandDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| {
            let start = def.clone().cleaned();
            let (kept, shown) = (
                Rc::new(RefCell::new(start.clone())),
                Rc::new(Cell::new(true)),
            );
            let (d, s) = (kept.clone(), shown.clone());
            let toggle = w.rt.event_name(TOGGLE_SQUARE);
            w.listen(toggle, move |w, msg| {
                let Some(target) = msg.payload.downcast_ref::<Arc<str>>() else {
                    return;
                };
                if msg.target.is_none() && (target.is_empty() || **target != *d.borrow().name) {
                    return;
                }
                let showing = !s.get();
                s.set(showing);
                w.set_visible(item, Visible::Shown(showing));
                if !showing && w.focus.is_some_and(|(focused, _)| focused == item) {
                    w.set_focus(None);
                }
                send(
                    w,
                    item,
                    if showing { SQUARE_SHOWN } else { SQUARE_HIDDEN },
                    target,
                );
            });
            Kept {
                def: kept,
                start,
                version: Cell::new(0),
                shape: w.signal(0),
                shown,
                edit: self.edit.get(),
            }
        })
    }

    /// Follows edit mode as the Stage confirms it (`ShellEvent::Mode`), so that text areas show
    /// their bounds while it is on. Called once, at install.
    pub fn follow_mode(&self, w: &mut World) {
        if self.edit.get().is_some() {
            return;
        }
        let root = w.rt.root();
        let edit = w.within(root, |w| w.signal(false));
        self.edit.set(Some(edit));
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
            if let ShellEvent::Mode { edit: on } = *ev
                && w.peek(edit) != Some(on)
            {
                w.set(edit, on);
            }
        }));
    }

    /// Declares `item` as a Sand with `def`: its kept state is made now, and its builder given.
    pub fn declare(self: &Rc<Self>, w: &mut World, item: ItemId, def: SandDef) -> Builder {
        self.keep(w, item, &def);
        sand(self.clone(), def)
    }

    /// The settings of `item` now.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<SandDef> {
        self.kept.get(w, item).map(|k| k.def.borrow().clone())
    }

    /// How many times what `item` saves has changed.
    pub fn version(&self, w: &World, item: ItemId) -> Option<u64> {
        self.kept.get(w, item).map(|k| k.version.get())
    }

    /// Whether `item` is shown, as [`TOGGLE_SQUARE`] left it.
    pub fn shown(&self, w: &World, item: ItemId) -> Option<bool> {
        self.kept.get(w, item).map(|k| k.shown.get())
    }

    /// Changes the settings of `item` (the Sand's settings panel and the text page): `change`
    /// gets them, what it leaves is cleaned and kept, and the rows are built again. False for an
    /// item that is no Sand.
    pub fn change(&self, w: &mut World, item: ItemId, change: impl FnOnce(&mut SandDef)) -> bool {
        let Some(k) = self.kept.get(w, item) else {
            return false;
        };
        let mut next = k.def.borrow().clone();
        change(&mut next);
        let next = next.cleaned();
        if *k.def.borrow() == next {
            return true;
        }
        *k.def.borrow_mut() = next;
        k.changed();
        let shape = w.peek(k.shape).unwrap_or(0);
        w.set(k.shape, shape.wrapping_add(1));
        true
    }

    /// "Reset": the settings `item` was declared with, its text as it is (S28).
    pub fn reset(&self, w: &mut World, item: ItemId) -> bool {
        let Some(k) = self.kept.get(w, item) else {
            return false;
        };
        let start = k.start.clone();
        self.change(w, item, move |d| {
            let texts: Vec<Arc<str>> = d.areas.iter().map(|a| a.text.clone()).collect();
            *d = start;
            for (a, text) in d.areas.iter_mut().zip(texts) {
                a.text = text;
            }
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.placed.borrow_mut().remove(&item);
        self.inventory_changed(w);
        self.kept.forget(w, item);
    }
}

/// The Square's look, the old canvas item's: the Sand background, the Sand border at the "Sand
/// border thickness", the "Sand roundness" — the item's own values, its type's, all Sands', the
/// theme's. A button looks the same under the pointer, as the old Squares did.
pub fn square_visual() -> Visual {
    look::sand_visual()
}

/// A text area's mark in edit mode: a line of one px in the accent colour around it (the old
/// `sand_text::boundaries` outline).
const AREA_MARK: Visual = Visual {
    fill: 0,
    border: 1.0,
    border_colour: look::ACCENT,
    radius: 0.0,
    shadow: None,
};

/// An editable text area's field: the accent border at the control border thickness, its text
/// against the border's inner edge, as the old `text_editor` drew it (its 6 px of padding never
/// showed in release rolling-271-1).
const FIELD_VISUAL: Visual = Visual {
    fill: 0,
    border: look::EDGE,
    border_colour: look::ACCENT,
    radius: 0.0,
    shadow: None,
};
const FIELD_PAD: f32 = 0.0;

/// How far outside a Square its focus ring is drawn: the old `Outline::offset` of 4 px.
const SQUARE_RING_OFFSET: f32 = 4.0;

/// Optional live layer under the Square's authored text. The host owns
/// the stream lifetime independently of the portable Sand definition.
#[derive(Debug)]
pub struct Presentation(pub fn(&mut World, ItemId, NodeIdx));

/// The builder of a Sand.
pub fn sand(store: Rc<Store>, def: SandDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.keep(w, item, &def);
        let store = store.clone();
        w.effect(move |w| {
            let _ = w.get(k.shape);
            let k = k.clone();
            let store = store.clone();
            w.untrack(move |w| build(w, item, root, &k, store));
        });
    })
}

/// The Sand's rows from its kept settings: the Square, then each text area.
fn build(w: &mut World, item: ItemId, root: NodeIdx, k: &Rc<Kept>, store: Rc<Store>) {
    let d = k.def.borrow().clone();
    let grows = d.areas.iter().any(|a| a.overflow == TextOverflow::Grow);
    let height = if grows {
        Sizing::Fit
    } else {
        Sizing::Fill(1.0)
    };
    w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(height));
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            min: [0.0, if grows { MIN_HEIGHT } else { 0.0 }],
            ..LayoutStyle::default().w(Sizing::Fill(1.0)).h(height)
        },
        square_visual(),
    );
    let button = d.is_button();
    let label: Arc<str> = if d.name.is_empty() {
        d.areas
            .iter()
            .find(|a| button && !a.text.trim().is_empty())
            .map_or_else(|| Arc::from(SQUARE), |a| a.text.clone())
    } else {
        d.name.clone()
    };
    if button {
        // The native event channel follows the stable placement and this part.
        // Legacy names remain presentation data and still drive the old handlers.
        w.part_key(frame, "square.activate");
        let (name, event, toggles) = (d.name.clone(), d.event.clone(), d.toggles.clone());
        look::make_button(w, frame, Some(label), move |w| {
            if !event.is_empty() {
                send(w, item, &event, &name);
            }
            if let Some(pid) = d.local_target {
                let Some((to, detail)) = store
                    .target(item, pid)
                    .and_then(|to| store.settings(w, to).map(|s| (to, s)))
                else {
                    w.notices
                        .push("This copy has no target. Choose one in Sand settings.".into());
                    return;
                };
                let source = w.kept_scope(item);
                let event = w.rt.event_name(TOGGLE_SQUARE);
                w.emit_to(source, event, Rc::new(detail.name), Some(to));
            } else if !toggles.is_empty() {
                send(w, item, TOGGLE_SQUARE, &toggles);
            }
        });
        w.rows.handlers.entry(frame).or_default().ring_offset = Some(SQUARE_RING_OFFSET);
    } else {
        look::block_input(w, frame);
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(label),
                ..Default::default()
            },
        );
    }
    if d.hover {
        let name = d.name.clone();
        w.on_hover(frame, move |w, _n, on| {
            send(w, item, if on { HOVERED_ON } else { HOVERED_OFF }, &name)
        });
    }
    if let Some(layer) = w.ext::<Presentation>() {
        (layer.0)(w, item, frame);
    }
    let edit = k.edit;
    for (index, a) in d.areas.iter().enumerate() {
        area(w, frame, k, index, a, edit);
    }
}

/// One text area under the Square: a scroll container at its place, its text inside. An editable
/// area is the old text editor: the accent border and 6 px of padding. In edit mode every area
/// shows its bounds (`edit`, the mode the Stage confirmed).
fn area(
    w: &mut World,
    frame: NodeIdx,
    k: &Rc<Kept>,
    index: usize,
    a: &TextArea,
    edit: Option<Signal<bool>>,
) {
    let grow = a.overflow == TextOverflow::Grow;
    let (at, size, inset) = match a.rect {
        Some([x, y, width, height]) => ([x, y], [Sizing::Fixed(width), Sizing::Fixed(height)], 0.0),
        None => ([0.0, 0.0], [Sizing::Fill(1.0), Sizing::Fill(1.0)], INSET),
    };
    let least = match (grow, a.rect) {
        (true, Some([.., height])) => height,
        _ => 0.0,
    };
    let h = if grow { Sizing::Fit } else { size[1] };
    let place = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Column,
            free_pos: at,
            size: [size[0], h],
            min: [0.0, least],
            padding: [inset; 4],
            ..LayoutStyle::default()
        },
        Visual::NONE,
    );
    let rest = if a.editable {
        FIELD_VISUAL
    } else {
        Visual::NONE
    };
    let host = w.node(
        place,
        NodeKind::Scroll,
        LayoutStyle {
            dir: Dir::Column,
            size: [
                Sizing::Fill(1.0),
                if grow { Sizing::Fit } else { Sizing::Fill(1.0) },
            ],
            min: [0.0, (least - 2.0 * inset).max(0.0)],
            padding: [if a.editable { FIELD_PAD } else { 0.0 }; 4],
            overflow: [
                if a.wrap {
                    Overflow::Clip
                } else {
                    Overflow::Scroll
                },
                if grow {
                    Overflow::Clip
                } else {
                    Overflow::Scroll
                },
            ],
            ..LayoutStyle::default()
        },
        rest,
    );
    if let Some(edit) = edit
        && !a.editable
    {
        w.effect(move |w| {
            let on = w.get(edit);
            w.untrack(|w| w.set_visual(host, if on { AREA_MARK } else { rest }));
        });
    }
    let line = LayoutStyle::default().w(Sizing::Fill(1.0));
    if a.editable {
        let field = w.field(
            host,
            line,
            Visual::NONE,
            look::text(a.text_size.unwrap_or(TEXT_SIZE), SAND_INK),
            FieldBinding::Local,
            true,
        );
        w.semantics(
            field,
            Semantics {
                role: Role::TextInput,
                name: Some(EDITABLE_TEXT.into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&field) {
            fs.field.max_chars = MAX_CHARS;
        }
        if !a.text.is_empty() {
            w.set_field_text(field, &a.text);
        }
        let k = k.clone();
        w.effect(move |w| {
            if let Some((text, _)) = w.field_value(field) {
                if k.def
                    .borrow()
                    .areas
                    .get(index)
                    .is_some_and(|a| a.text != text)
                {
                    w.report_operation(w.rows.item[field as usize], "edit a text Sand");
                }
                k.typed(index, &text);
            }
        });
    } else {
        let text = w.label(
            host,
            line,
            look::text(a.text_size.unwrap_or(TEXT_SIZE), SAND_INK),
            &a.text,
        );
        w.semantics(
            text,
            Semantics {
                role: Role::Label,
                name: Some(STATIC_TEXT.into()),
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_round_trip_and_bad_ones_are_left_out() {
        let areas = vec![
            TextArea::new(false, "Plain \"text\"\nline two"),
            TextArea {
                wrap: false,
                overflow: TextOverflow::Grow,
                ..TextArea::placed(true)
            },
            TextArea {
                text_size: Some(14.0),
                rect: Some([0.0, 0.0, 400.0, 40.0]),
                ..TextArea::new(false, "A caption")
            },
        ];
        assert_eq!(areas_from_json(&areas_json(&areas)), areas, "S26");
        assert!(areas_from_json(r#"[{"text":"a","size":1000}]"#).is_empty());
        assert!(areas_from_json("not json").is_empty() && areas_from_json("{}").is_empty());
        let bad = r#"[{"rect":[-1,0,10,10],"text":"a"},{"rect":[0,0,0.5,10],"text":"b"},{"rect":[0,0,10],"text":"c"},{"text":"kept"}]"#;
        let got = areas_from_json(bad);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (
                &*got[0].text,
                got[0].editable,
                got[0].wrap,
                got[0].overflow,
                got[0].rect
            ),
            ("kept", false, true, TextOverflow::Scroll, None)
        );
        let many = format!("[{}]", vec![r#"{"text":"x"}"#; MAX_AREAS + 8].join(","));
        assert_eq!(areas_from_json(&many).len(), MAX_AREAS, "S22");
    }

    #[test]
    fn text_and_names_keep_their_limits() {
        let long = "é".repeat(MAX_CHARS + 10);
        assert_eq!(cut(&long).chars().count(), MAX_CHARS);
        assert!(
            TextArea::new(true, &long).valid(),
            "a new area takes the first 4,096 characters"
        );
        assert!(
            !TextArea {
                text: Arc::from(long.as_str()),
                ..TextArea::new(true, "")
            }
            .valid()
        );
        assert_eq!(&*name("  reply  "), "reply");
        assert_eq!(&*name(&"n".repeat(MAX_NAME_BYTES + 1)), "");
        assert_eq!(&*name("a\nb"), "");
        let def = SandDef {
            name: " a ".into(),
            event: "x\0".into(),
            toggles: "b".into(),
            local_target: None,
            hover: false,
            areas: vec![TextArea {
                rect: Some([f32::NAN, 0.0, 1.0, 1.0]),
                ..TextArea::new(false, "")
            }],
        }
        .cleaned();
        assert_eq!(
            (&*def.name, &*def.event, &*def.toggles, def.areas.len()),
            ("a", "", "b", 0)
        );
        assert!(def.is_button() && !SandDef::square().is_button());
        assert_eq!(
            (
                SandDef::plain_text().areas.len(),
                SandDef::editable_text("hi").areas[0].editable
            ),
            (1, true)
        );
    }
}
