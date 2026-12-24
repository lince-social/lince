use crate::rows::NodeIdx;
use crate::world::World;
use lince_wire::{ItemId, Kind, Prim, Rect, chunk_flags};

pub const SCRIM_ALPHA: u8 = 153;
pub const SCRIM_RADIUS: f32 = 4.0;
pub const SCRIM_GROW: f32 = 2.0;

impl World {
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

    pub fn is_over_effect(&self, item: ItemId) -> bool {
        self.over_effect.contains(&item)
    }
}

pub(crate) fn drops_fill(w: &World, n: NodeIdx) -> bool {
    if w.over_effect.is_empty() {
        return false;
    }
    let item = w.rows.item[n as usize];
    w.over_effect.contains(&item) && w.items.get(&item).is_some_and(|it| it.root == n)
}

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

pub(crate) fn chunk_flag(w: &World, item: ItemId) -> u32 {
    if w.over_effect.contains(&item) {
        chunk_flags::OVER_EFFECT
    } else {
        0
    }
}
