//! The Layout panel of an item (the product's `layout/panel.rs`): how wide and tall the item is,
//! and by what rule.
//!
//! An item takes one thing of the product's layout rules today: its **size**.
//! Its box is the Stage's; an element whose content decides its height says so itself (its root
//! fits its content) and the Stage follows. So the panel shows each axis's rule — Fixed, or Fit
//! contents where the element fits — and sets the exact size of a fixed one: typed, checked,
//! then asked of the Program ([`Host::resize`]), which resizes the placement from its top-left
//! corner and saves it.
//!
//! Everything else of the product's panel belongs to a Sand that lays out the items inside it:
//! Fill parent, minimum and maximum, overflow, wrapping, the arrangement and its columns, padding,
//! gap, the place in a parent. A container Sand is not built (`crates/sands/HANDOFF.md`,
//! "Design note: a Sand as a container"), so those are listed with a plain "not available yet".
//!
//! [`section`] is the panel's rows for one item, closed until asked for. It is hosted where one
//! item's actions are (the edit panel's General page); the state — which item's panel is open,
//! what the last action said — outlives the rows ([`LayoutPanel`], a World extension).

use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Placed};
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const OPEN: &str = "Layout…";
pub const CLOSE: &str = "Close layout";
pub const APPLY: &str = "Apply size";
pub const MODES: [&str; 3] = ["Fixed", "Fit contents", "Fill parent"];
/// The smallest box the Stage leaves an item (a pointer resize's minimum), and the largest side.
pub const MIN: [f32; 2] = [48.0, 24.0];
pub const MAX: f32 = 100_000.0;
pub const BAD_NUMBER: &str = "Use numbers for the width and the height.";
pub const BAD_SIZE: &str = "Use a width from 48 to 100000 and a height from 24 to 100000.";
pub const NO_PROGRAM: &str = "The size cannot be set here: nothing carries it out.";
pub const REFUSED: &str = "This item is no longer available.";
pub const APPLIED: &str = "Size applied.";
pub const FIT_NOTE: &str = "This item's content sets its height: the height follows the content, and only the width is applied.";
pub const CONTAINER: &str = "Inside an enclosing Sand";
pub const CONTAINER_NOTE: &str = "Not available yet: Fill parent, minimum and maximum sizes, overflow (Clip or Scroll), text wrapping, the arrangement (Free, Row, Column, Grid) and its columns, padding and gap, and the position and order in a parent. They belong to a Sand that lays out the items inside it, which is not built.";

/// The Program's side: it resizes the item's placement and saves the new size.
pub trait Host {
    /// `false`: the item cannot be resized now.
    fn resize(&self, w: &mut World, item: ItemId, size: [f32; 2]) -> bool;
}

/// The panel's state, a World extension ([`LayoutPanel::of`]).
pub struct LayoutPanel {
    /// The item whose panel is open.
    pub open: Signal<Option<ItemId>>,
    /// What the last action said.
    pub message: Signal<Arc<str>>,
    host: RefCell<Option<Rc<dyn Host>>>,
}

impl std::fmt::Debug for LayoutPanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutPanel")
            .field("hosted", &self.host.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl LayoutPanel {
    /// The program's one; made at the first call, in a scope of its own under the root.
    pub fn of(w: &mut World) -> Rc<LayoutPanel> {
        if let Some(p) = w.ext::<LayoutPanel>() {
            return p;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let p = w.within(scope, |w| {
            Rc::new(LayoutPanel {
                open: w.signal(None),
                message: w.signal(Arc::from("")),
                host: RefCell::new(None),
            })
        });
        w.set_ext(p.clone());
        p
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.host.borrow_mut() = Some(host);
    }

    fn host(&self) -> Option<Rc<dyn Host>> {
        self.host.borrow().clone()
    }
}

/// The size two typed fields say, or why they say none.
pub fn typed_size(width: &str, height: &str) -> Result<[f32; 2], &'static str> {
    let (Ok(w), Ok(h)) = (width.trim().parse::<f32>(), height.trim().parse::<f32>()) else {
        return Err(BAD_NUMBER);
    };
    if !(w.is_finite() && h.is_finite())
        || !(MIN[0]..=MAX).contains(&w)
        || !(MIN[1]..=MAX).contains(&h)
    {
        return Err(BAD_SIZE);
    }
    Ok([w, h])
}

/// Whether the element's own content decides its size on `axis` (its root fits its content).
/// `false` for an element whose rows are not built.
pub fn fits(w: &World, item: ItemId, axis: usize) -> bool {
    let Some(root) = w.items.get(&item).map(|i| i.root) else {
        return false;
    };
    w.rows.is_live(root)
        && matches!(
            w.styles.l(w.rows.lstyle[root as usize]).size[axis],
            Sizing::Fit
        )
}

/// The Layout panel's rows for `item` under `parent`: a button that opens it, and the panel
/// while it is open for this item.
pub fn section(w: &mut World, parent: NodeIdx, m: &Rc<Model>, item: ItemId) {
    let state = LayoutPanel::of(w);
    let open = state.open;
    let s = state.clone();
    look::toggle(
        w,
        parent,
        move |w| {
            Arc::from(if w.get(open) == Some(item) {
                CLOSE
            } else {
                OPEN
            })
        },
        move |w| {
            let shown = w.peek(s.open).flatten() == Some(item);
            w.set(s.open, if shown { None } else { Some(item) });
            w.set(s.message, Arc::from(""));
        },
    );
    let holder = look::column(w, parent, 0.0);
    let m = m.clone();
    w.effect(move |w| {
        if w.get(open) != Some(item) {
            return;
        }
        w.untrack(|w| panel(w, holder, &state, &m, item));
    });
}

/// One axis's rule: its name with the rule in force, then the three rules, the one in force
/// marked and the others disabled (an item cannot be given another rule today).
fn axis(w: &mut World, card: NodeIdx, item: ItemId, at: usize) {
    let title = ["Width", "Height"][at];
    let fit = fits(w, item, at);
    look::value_label(
        w,
        card,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        title,
        move |w| {
            format!(
                "{title}: {} · {} px",
                if fit { MODES[1] } else { MODES[0] },
                w.item_size(item)[at].round()
            )
            .into()
        },
    );
    let row = look::row(w, card, 6.0);
    for (k, mode) in MODES.into_iter().enumerate() {
        let chosen = k == usize::from(fit);
        let b = w.label(
            row,
            LayoutStyle::default().pad(4.0),
            look::text(SMALL, if chosen { ACCENT } else { MUTED }),
            mode,
        );
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(format!("{title}: {mode}").into()),
                selected: Some(chosen),
                disabled: !chosen,
                ..Default::default()
            },
        );
    }
}

fn panel(w: &mut World, holder: NodeIdx, state: &Rc<LayoutPanel>, m: &Rc<Model>, item: ItemId) {
    let card = w.node(
        holder,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(6.0),
        look::field_visual(),
    );
    let model = m.clone();
    look::value_label(
        w,
        card,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        "Layout",
        move |w| format!("Layout · {}", model.placed_name(w, Placed::Item(item))).into(),
    );
    w.semantics(
        card,
        Semantics {
            role: Role::Group,
            name: Some("Layout".into()),
            ..Default::default()
        },
    );
    axis(w, card, item, 0);
    axis(w, card, item, 1);
    let fit_height = fits(w, item, 1);
    if fit_height {
        look::paragraph(w, card, SMALL, MUTED, FIT_NOTE);
    }
    let [width, height] = w.item_size(item);
    let row = look::row(w, card, 6.0);
    look::label(w, row, SMALL, MUTED, "Width");
    let wf = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(84.0)).pad(4.0),
        "Layout width",
        &format!("{}", width.round()),
        16,
    );
    look::label(w, row, SMALL, MUTED, "Height");
    let hf = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(84.0)).pad(4.0),
        "Layout height",
        &format!("{}", height.round()),
        16,
    );
    let s = state.clone();
    let apply = Rc::new(move |w: &mut World| {
        let said = match typed_size(&look::field_text(w, wf), &look::field_text(w, hf)) {
            Err(why) => why,
            Ok(mut size) => {
                if fit_height {
                    size[1] = w.item_size(item)[1].max(MIN[1]);
                }
                match s.host() {
                    None => NO_PROGRAM,
                    Some(host) if host.resize(w, item, size) => APPLIED,
                    Some(_) => REFUSED,
                }
            }
        };
        w.set(s.message, Arc::from(said));
    });
    let a = apply.clone();
    look::button(w, row, APPLY, move |w| a(w));
    for f in [wf, hf] {
        let a = apply.clone();
        look::on_submit(w, f, move |w| a(w));
    }
    let message = state.message;
    look::status(w, card, "Layout status", move |w| w.get(message));
    crate::layout_container::section(w, card, item);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_size_is_two_numbers_within_what_the_stage_leaves() {
        assert_eq!(typed_size(" 640 ", "480.5"), Ok([640.0, 480.5]));
        assert_eq!(typed_size("wide", "480"), Err(BAD_NUMBER));
        assert_eq!(typed_size("", "480"), Err(BAD_NUMBER));
        assert_eq!(typed_size("47", "480"), Err(BAD_SIZE));
        assert_eq!(typed_size("640", "23"), Err(BAD_SIZE));
        assert_eq!(typed_size("100001", "480"), Err(BAD_SIZE));
        assert_eq!(typed_size("inf", "480"), Err(BAD_SIZE));
        assert_eq!(typed_size("NaN", "480"), Err(BAD_SIZE));
    }
}
