//! The container part of an item's Layout panel (the product's `layout/panel.rs` over
//! `layout/engine.rs`): the rules by which an item is sized inside an enclosing item, and by
//! which it lays out the items inside it.
//!
//! Each axis is Fixed (the item's own size), Fit contents or Fill parent, with a minimum and a
//! maximum; an item that holds others arranges them Free, in a Row, in a Column or in a Grid of
//! so many columns, with padding round them and a gap between them. "Put inside the item under
//! it" makes the item a member of the element its centre lies over; "Take out" frees it. The
//! Stage solves the layout and places the members (`lince_wire::container`, stage DS-123); this
//! page only edits the rules and asks ([`Host`], the Program's side, which also saves them).
//!
//! Overflow is chosen and saved here, per axis. Scroll is carried out by the Stage (the wheel
//! over the item moves what is inside it, stage DS-134). Cutting what does not fit at the item's
//! box — Clip, and the cut of Scroll — is the Stage's placement clip, which runs only behind
//! `lince_wire::unvalidated` until it has been validated; the page says which of the two holds
//! ([`overflow_note`]).
//!
//! [`section`] is the page's rows inside the Layout panel's card; the state that outlives them —
//! what the last action said — is [`Containers`], a World extension.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing as Size};
use lince_content::vocab::ItemId;
use lince_content::vocab::container::{Flow, LIMIT, LayoutRules, MAX_COLUMNS, Overflow, Sizing};
use lince_content::vocab::unvalidated;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Inside an enclosing item, and as one";
pub const APPLY: &str = "Apply layout";
pub const PUT_INSIDE: &str = "Put inside the item under it";
pub const TAKE_OUT: &str = "Take out";
pub const INSIDE: &str = "It is inside another item: that item places it.";
pub const OUTSIDE: &str = "It is inside no item.";
pub const NO_PROGRAM: &str = "Layout rules cannot be set here: nothing carries them out.";
pub const NOT_SAVED: &str = "This item takes no layout rules: only saved elements do.";
pub const REFUSED: &str = "This item is no longer available.";
pub const APPLIED: &str = "Layout applied.";
pub const ASKED: &str = "Asked.";
pub const BAD_NUMBER: &str =
    "Use numbers for the minimums, the maximums, the columns, the padding and the gap.";
pub const BAD_BOUNDS: &str =
    "Use minimums and maximums from 1 to 100000, each minimum at most its maximum.";
pub const BAD_COLUMNS: &str = "Use 1 to 128 columns.";
pub const BAD_SPACE: &str = "Use a padding and a gap from 0 to 100000.";
/// What the page says of overflow while items are not cut at the box (the placement clip is
/// behind the gate of unvalidated GPU paths).
pub const OVERFLOW_NOTE: &str = "Scroll moves the items inside with the wheel. Cutting them at the box is not available yet: items that do not fit show past it.";
/// What it says once they are.
pub const OVERFLOW_NOTE_CUT: &str = "Clip cuts items that do not fit at the box. Scroll cuts them too and moves them with the wheel.";

/// The page's line on overflow: whether items are cut at the box in this run.
pub fn overflow_note() -> &'static str {
    if unvalidated::allows(unvalidated::path::PLACEMENT_CLIP) {
        OVERFLOW_NOTE_CUT
    } else {
        OVERFLOW_NOTE
    }
}

/// The Program's side: it keeps an item's rules with its saved placement and tells the Stage.
pub trait Host {
    /// The item's rules (the default when it has none) and whether it is inside another item;
    /// `None` for an item that takes no rules.
    fn rules(&self, w: &mut World, item: ItemId) -> Option<(LayoutRules, bool)>;
    /// Sets and saves the rules; `false`: the item is gone.
    fn set_rules(&self, w: &mut World, item: ItemId, rules: LayoutRules) -> bool;
    /// Puts the item inside the element under its centre (`inside`) or takes it out of the one
    /// it is in. What came of it is said later through [`Containers::say`]. `false`: it cannot
    /// be asked now.
    fn enclose(&self, w: &mut World, item: ItemId, inside: bool) -> bool;
}

/// The page's state, a World extension ([`Containers::of`]).
pub struct Containers {
    /// What the last action said.
    pub message: Signal<Arc<str>>,
    /// Counts what the Program said since: the "inside" line reads it again.
    pub revision: Signal<u32>,
    host: RefCell<Option<Rc<dyn Host>>>,
}

impl std::fmt::Debug for Containers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Containers")
            .field("hosted", &self.host.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl Containers {
    /// The program's one; made at the first call, in a scope of its own under the root.
    pub fn of(w: &mut World) -> Rc<Containers> {
        if let Some(c) = w.ext::<Containers>() {
            return c;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let c = w.within(scope, |w| {
            Rc::new(Containers {
                message: w.signal(Arc::from("")),
                revision: w.signal(0),
                host: RefCell::new(None),
            })
        });
        w.set_ext(c.clone());
        c
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.host.borrow_mut() = Some(host);
    }

    fn host(&self) -> Option<Rc<dyn Host>> {
        self.host.borrow().clone()
    }

    /// Read the saved rules again when the user applies an edit.
    pub fn current(&self, w: &mut World, item: ItemId) -> Option<LayoutRules> {
        w.get(self.revision);
        self.host()?.rules(w, item).map(|(rules, _)| rules)
    }

    /// The Program says what came of an action (an item put inside another, or refused).
    pub fn say(&self, w: &mut World, text: &str) {
        w.set(self.message, Arc::from(text));
        let n = w.peek(self.revision).unwrap_or(0);
        w.set(self.revision, n.wrapping_add(1));
    }
}

pub fn sizing_name(s: Sizing) -> &'static str {
    match s {
        Sizing::Fixed => "Fixed",
        Sizing::Fit => "Fit contents",
        Sizing::Fill => "Fill parent",
    }
}

pub fn flow_name(f: Flow) -> &'static str {
    match f {
        Flow::Free => "Free",
        Flow::Row => "Row",
        Flow::Column => "Column",
        Flow::Grid => "Grid",
    }
}

pub fn overflow_name(o: Overflow) -> &'static str {
    match o {
        Overflow::Visible => "Visible",
        Overflow::Clip => "Clip",
        Overflow::Scroll => "Scroll",
    }
}

fn next_sizing(s: Sizing) -> Sizing {
    match s {
        Sizing::Fixed => Sizing::Fit,
        Sizing::Fit => Sizing::Fill,
        Sizing::Fill => Sizing::Fixed,
    }
}

fn next_flow(f: Flow) -> Flow {
    match f {
        Flow::Free => Flow::Row,
        Flow::Row => Flow::Column,
        Flow::Column => Flow::Grid,
        Flow::Grid => Flow::Free,
    }
}

fn next_overflow(o: Overflow) -> Overflow {
    match o {
        Overflow::Visible => Overflow::Clip,
        Overflow::Clip => Overflow::Scroll,
        Overflow::Scroll => Overflow::Visible,
    }
}

/// The rules the page's choices and typed fields say — the bounds of the width and the height
/// (minimum, maximum, minimum, maximum), the columns, the padding and the gap — or why they say
/// none.
pub fn typed(
    choices: LayoutRules,
    bounds: [&str; 4],
    columns: &str,
    padding: &str,
    gap: &str,
) -> Result<LayoutRules, &'static str> {
    let number = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    let (Some(b0), Some(b1), Some(b2), Some(b3), Ok(columns), Some(padding), Some(gap)) = (
        number(bounds[0]),
        number(bounds[1]),
        number(bounds[2]),
        number(bounds[3]),
        columns.trim().parse::<u16>(),
        number(padding),
        number(gap),
    ) else {
        return Err(BAD_NUMBER);
    };
    let mut rules = choices;
    for (axis, (min, max)) in [(b0, b1), (b2, b3)].into_iter().enumerate() {
        if !(1.0..=LIMIT).contains(&min) || !(1.0..=LIMIT).contains(&max) || min > max {
            return Err(BAD_BOUNDS);
        }
        rules.axes[axis].min = min;
        rules.axes[axis].max = max;
    }
    if !(1..=MAX_COLUMNS).contains(&columns) {
        return Err(BAD_COLUMNS);
    }
    if !(0.0..=LIMIT).contains(&padding) || !(0.0..=LIMIT).contains(&gap) {
        return Err(BAD_SPACE);
    }
    rules.columns = columns;
    rules.padding = padding;
    rules.gap = gap;
    Ok(rules)
}

fn field(w: &mut World, row: NodeIdx, name: &str, value: f32) -> NodeIdx {
    look::label(w, row, SMALL, MUTED, name);
    look::input(
        w,
        row,
        LayoutStyle::default().w(Size::Fixed(72.0)).pad(4.0),
        &format!("Layout {name}"),
        &format!("{value}"),
        16,
    )
}

/// The container rows for `item` inside the Layout panel's card `card`.
pub fn section(w: &mut World, card: NodeIdx, item: ItemId) {
    let state = Containers::of(w);
    look::label(w, card, BODY, INK, TITLE);
    let Some(host) = state.host() else {
        look::paragraph(w, card, SMALL, MUTED, NO_PROGRAM);
        return;
    };
    let Some((rules, _)) = host.rules(w, item) else {
        look::paragraph(w, card, SMALL, MUTED, NOT_SAVED);
        return;
    };
    let draft = w.signal(rules);
    let choices = look::row(w, card, 6.0);
    for (axis, title) in ["Width", "Height"].into_iter().enumerate() {
        look::toggle(
            w,
            choices,
            move |w| format!("{title}: {}", sizing_name(w.get(draft).axes[axis].sizing)).into(),
            move |w| {
                let mut r = w.peek(draft).unwrap_or(rules);
                r.axes[axis].sizing = next_sizing(r.axes[axis].sizing);
                w.set(draft, r);
            },
        );
    }
    let bounds = look::row(w, card, 6.0);
    let fields = [
        field(w, bounds, "width minimum", rules.axes[0].min),
        field(w, bounds, "width maximum", rules.axes[0].max),
        field(w, bounds, "height minimum", rules.axes[1].min),
        field(w, bounds, "height maximum", rules.axes[1].max),
    ];
    let inside = look::row(w, card, 6.0);
    look::toggle(
        w,
        inside,
        move |w| format!("Arrangement: {}", flow_name(w.get(draft).flow)).into(),
        move |w| {
            let mut r = w.peek(draft).unwrap_or(rules);
            r.flow = next_flow(r.flow);
            w.set(draft, r);
        },
    );
    for (axis, title) in ["Horizontal overflow", "Vertical overflow"]
        .into_iter()
        .enumerate()
    {
        look::toggle(
            w,
            inside,
            move |w| format!("{title}: {}", overflow_name(w.get(draft).overflow[axis])).into(),
            move |w| {
                let mut r = w.peek(draft).unwrap_or(rules);
                r.overflow[axis] = next_overflow(r.overflow[axis]);
                w.set(draft, r);
            },
        );
    }
    let space = look::row(w, card, 6.0);
    let columns = field(w, space, "columns", f32::from(rules.columns));
    let padding = field(w, space, "padding", rules.padding);
    let gap = field(w, space, "gap", rules.gap);
    look::paragraph(w, card, SMALL, MUTED, overflow_note());
    let (s, h) = (state.clone(), host.clone());
    let apply = Rc::new(move |w: &mut World| {
        let texts = fields.map(|f| look::field_text(w, f));
        let chosen = w.peek(draft).unwrap_or(rules);
        let said = match typed(
            chosen,
            [&texts[0], &texts[1], &texts[2], &texts[3]],
            &look::field_text(w, columns),
            &look::field_text(w, padding),
            &look::field_text(w, gap),
        ) {
            Err(why) => why,
            Ok(rules) if h.set_rules(w, item, rules) => {
                w.notify(s.revision.id);
                APPLIED
            }
            Ok(_) => REFUSED,
        };
        w.set(s.message, Arc::from(said));
    });
    let actions = look::row(w, card, 6.0);
    let a = apply.clone();
    look::button(w, actions, APPLY, move |w| a(w));
    for f in fields.into_iter().chain([columns, padding, gap]) {
        let a = apply.clone();
        look::on_submit(w, f, move |w| a(w));
    }
    let revision = state.revision;
    let h = host.clone();
    look::value_label(
        w,
        card,
        LayoutStyle::default().w(Size::Fill(1.0)),
        SMALL,
        MUTED,
        "Enclosing item",
        move |w| {
            let _ = w.get(revision);
            Arc::from(if h.rules(w, item).is_some_and(|(_, inside)| inside) {
                INSIDE
            } else {
                OUTSIDE
            })
        },
    );
    let membership = look::row(w, card, 6.0);
    for (label, put) in [(PUT_INSIDE, true), (TAKE_OUT, false)] {
        let (s, h) = (state.clone(), host.clone());
        look::button(w, membership, label, move |w| {
            let said = if h.enclose(w, item, put) {
                ASKED
            } else {
                REFUSED
            };
            w.set(s.message, Arc::from(said));
        });
    }
    let message = state.message;
    look::status(w, card, "Container layout status", move |w| w.get(message));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_rules_keep_the_choices_and_take_the_numbers_within_their_ranges() {
        let choices = LayoutRules {
            flow: Flow::Grid,
            ..LayoutRules::default()
        };
        let rules =
            typed(choices, ["48", " 900.5 ", "1", "100000"], "3", "12", "6").expect("rules");
        assert_eq!(
            (rules.flow, rules.columns, rules.padding, rules.gap),
            (Flow::Grid, 3, 12.0, 6.0)
        );
        assert_eq!(
            (
                rules.axes[0].min,
                rules.axes[0].max,
                rules.axes[1].min,
                rules.axes[1].max
            ),
            (48.0, 900.5, 1.0, 100_000.0)
        );
        assert!(rules.valid());
        assert_eq!(
            typed(choices, ["wide", "900", "1", "100"], "3", "12", "6"),
            Err(BAD_NUMBER)
        );
        assert_eq!(
            typed(choices, ["48", "900", "1", "100"], "three", "12", "6"),
            Err(BAD_NUMBER)
        );
        assert_eq!(
            typed(choices, ["900", "48", "1", "100"], "3", "12", "6"),
            Err(BAD_BOUNDS)
        );
        assert_eq!(
            typed(choices, ["0", "48", "1", "100"], "3", "12", "6"),
            Err(BAD_BOUNDS)
        );
        assert_eq!(
            typed(choices, ["48", "900", "1", "100"], "0", "12", "6"),
            Err(BAD_COLUMNS)
        );
        assert_eq!(
            typed(choices, ["48", "900", "1", "100"], "129", "12", "6"),
            Err(BAD_COLUMNS)
        );
        assert_eq!(
            typed(choices, ["48", "900", "1", "100"], "3", "-1", "6"),
            Err(BAD_SPACE)
        );
    }

    #[test]
    fn the_choices_go_round() {
        assert_eq!(
            next_sizing(next_sizing(next_sizing(Sizing::Fixed))),
            Sizing::Fixed
        );
        assert_eq!(
            next_flow(next_flow(next_flow(next_flow(Flow::Free)))),
            Flow::Free
        );
        assert_eq!(
            next_overflow(next_overflow(next_overflow(Overflow::Visible))),
            Overflow::Visible
        );
    }
}
