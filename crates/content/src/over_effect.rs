//! Content drawn over an item's effect, kept legible (`02c` §7.2 "Legibility over effects";
//! stage DR-92).
//!
//! An item that shows a shader effect has the effect's picture as its backdrop: the Stage draws
//! that picture, then the item's own chunks over it. For that the item is encoded differently
//! while it is over its effect ([`World::set_over_effect`], said by the Program, which matches
//! effects to items):
//!
//! - its root box paints no fill and no border: the effect is its backdrop;
//! - every text node gets a scrim under its glyphs — one rounded box in the theme's surface colour
//!   at 60 % — so the text stays legible whatever the effect draws;
//! - every one of its chunks carries `chunk_flags::OVER_EFFECT`, which tells the Stage the item
//!   was encoded this way. The Stage draws an item over its effect only when all its chunks carry
//!   the flag; until then, and when the Stage's gate of unvalidated GPU paths is closed
//!   (`lince_wire::unvalidated`, path `over-effect`), it draws the effect's picture alone, as
//!   before.
//!
//! Nothing here is asked of the GPU that it did not draw before: the scrim is a `Rect` prim.
//! With the gate closed [`World::set_over_effect`] keeps nothing, so the item stays encoded as
//! ever.

use crate::rows::NodeIdx;
use crate::world::World;
use lince_wire::{ItemId, Kind, Prim, Rect, chunk_flags};

/// The scrim's opacity, of 255: 60 %.
pub const SCRIM_ALPHA: u8 = 153;
/// The scrim's corner radius and how far it reaches past the text's box, logical px.
pub const SCRIM_RADIUS: f32 = 4.0;
pub const SCRIM_GROW: f32 = 2.0;

impl World {
    /// Says whether `item` shows over a shader effect: its chunks are encoded again, without its
    /// root's fill and with a scrim under each text, and flagged for the Stage. Kept only where
    /// the Stage draws content over an effect (its gate of unvalidated GPU paths, `over-effect`);
    /// elsewhere this does nothing and the item is encoded as ever.
    pub fn set_over_effect(&mut self, item: ItemId, over: bool) {
        if over && !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVER_EFFECT) {
            return;
        }
        let changed = if over {
            self.over_effect.insert(item)
        } else {
            self.over_effect.remove(&item)
        };
        if !changed {
            return;
        }
        if let Some(owners) = self.items.get(&item).map(|it| it.chunks.clone()) {
            self.paint_dirty.extend(owners);
        }
    }

    /// Whether `item` is encoded to show over its effect.
    pub fn is_over_effect(&self, item: ItemId) -> bool {
        self.over_effect.contains(&item)
    }
}

/// Whether node `n` paints no fill of its own: the root of an item that shows over its effect.
pub(crate) fn drops_fill(w: &World, n: NodeIdx) -> bool {
    if w.over_effect.is_empty() {
        return false;
    }
    let item = w.rows.item[n as usize];
    w.over_effect.contains(&item) && w.items.get(&item).is_some_and(|it| it.root == n)
}

/// The scrim under text node `n`, whose box is `xywh` in the space of inner node `slot`: `None`
/// for an item that is not over an effect and for an empty box.
pub(crate) fn scrim(
    w: &mut World,
    n: NodeIdx,
    xywh: [f32; 4],
    slot: u32,
    clip: u32,
) -> Option<(Prim, Rect)> {
    if w.over_effect.is_empty() || !w.over_effect.contains(&w.rows.item[n as usize]) {
        return None;
    }
    if !(xywh[2] > 0.0 && xywh[3] > 0.0) {
        return None;
    }
    let colour = w
        .theme_of(w.rows.item[n as usize])
        .colour(crate::theme::faded(
            crate::theme::colour(crate::theme::slot::SURFACE),
            SCRIM_ALPHA,
        ));
    let style = w.styles.gpu_style(lince_wire::Style {
        radii: [SCRIM_RADIUS; 4],
        ..Default::default()
    });
    let r = [
        xywh[0] - SCRIM_GROW,
        xywh[1] - SCRIM_GROW,
        xywh[2] + 2.0 * SCRIM_GROW,
        xywh[3] + 2.0 * SCRIM_GROW,
    ];
    Some((
        Prim::rect(Kind::Rect, r, colour, 0, style, slot, clip),
        Rect::from_xywh(r[0], r[1], r[2], r[3]),
    ))
}

/// The flag every chunk of `item` carries while it is encoded to show over its effect.
pub(crate) fn chunk_flag(w: &World, item: ItemId) -> u32 {
    if w.over_effect.contains(&item) {
        chunk_flags::OVER_EFFECT
    } else {
        0
    }
}
