//! Nodes the Stage eases to their places (`PropPatch::Ease`; DECISIONS.md DS-131; the Time
//! Castle's bands falling in, falling out and blending to a new lane, TC37).
//!
//! Content describes a move once — the node's transform and opacity at the start, the ones it
//! ends with, a spring's frequency and its start — and the Stage writes the node on the way, as
//! it slides a placement (`shell/slides.rs`, DS-122) and turns a dial (`shell/spin.rs`, DS-94):
//!
//! - **Where it is comes from the clock each time**: a critically damped spring in closed form
//!   ([`crate::input::camera::Spring`], from 1 to 0, started at rest at the epoch) weighs the
//!   start against the end, entry by entry of the transform, and the two opacities. Nothing is
//!   accumulated, so a late or skipped step costs nothing but that step.
//! - **Stepped at the end of `on_mail`** ([`Stage::eases_due`]), at most once per refresh of the
//!   fastest output that shows the item's workspace; the next step is one more deadline of the
//!   input tick's (`Stage::input_deadline`). A step is the node's table entry, its opacity and
//!   the damage of the item's box grown by the ease's reach: no content is encoded again.
//! - **Nothing at rest.** An ease within [`SETTLED`] of its end writes the end itself and is
//!   gone; with none the look is one branch.
//! - **Nothing while unseen.** A node of an item that is hidden, or whose workspace no
//!   presentable output shows, takes its end at once.
//! - A later `SetLocal`, `Spin`, `Ease` or `Remove` of the slot replaces it.
//!
//! It is placement motion only: two table writes per step. Nothing here draws.

use crate::geom::Rect;
use crate::host::Host;
use crate::input::camera::Spring;
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::ItemId;

/// What is left of the way (1 at the start, 0 at the end) under which an ease is done.
pub const SETTLED: f64 = 0.002;
/// The frequencies an ease may have, per second: slower would never end, faster is a jump.
pub const OMEGA: [f32; 2] = [1.0, 120.0];

/// One node on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NodeEase {
    pub item: ItemId,
    pub slot: u32,
    /// The node's local transform at the start and at the end.
    from: [f32; 6],
    to: [f32; 6],
    /// Its opacity at the start and at the end.
    opacity: [f32; 2],
    /// What is left of the way: 1 at the epoch, 0 in the end.
    left: Spring,
    /// How far outside its item's box the node's content may reach on the way, px of the item.
    reach: f32,
    /// When it was last written (0: not yet).
    written_at: Ns,
}

/// The transform and the opacity of an ease with `left` of its way to go.
pub fn eased(from: &[f32; 6], to: &[f32; 6], opacity: [f32; 2], left: f64) -> ([f32; 6], f32) {
    let l = left.clamp(0.0, 1.0) as f32;
    (
        std::array::from_fn(|k| to[k] + (from[k] - to[k]) * l),
        (opacity[1] + (opacity[0] - opacity[1]) * l).clamp(0.0, 1.0),
    )
}

/// The nodes the Stage eases.
#[derive(Debug, Default)]
pub(crate) struct Eases {
    pub list: Vec<NodeEase>,
    /// When the next step is due.
    pub next: Option<Ns>,
    /// Nodes written by a step, and eases ended.
    pub counts: [u64; 2],
}

impl Eases {
    /// Content set, turned or removed node `slot`: the Stage eases it no more.
    pub fn forget(&mut self, slot: u32) {
        if !self.list.is_empty() {
            self.list.retain(|e| e.slot != slot);
        }
    }
}

impl<H: Host> Stage<H> {
    /// `PropPatch::Ease`: node `slot` of `item` is written where its ease has it now and eased
    /// from there on. Numbers that are none, or an item nobody can see, put it at its end at
    /// once.
    #[allow(clippy::too_many_arguments, reason = "an ease is these numbers")]
    pub(crate) fn set_ease(
        &mut self,
        item: ItemId,
        slot: u32,
        from: [f32; 6],
        to: [f32; 6],
        opacity: [f32; 2],
        omega: f32,
        epoch: Ns,
        reach: f32,
    ) {
        self.shell.eases.forget(slot);
        self.shell.spins.forget(slot);
        let finite = from
            .iter()
            .chain(&to)
            .chain(&opacity)
            .all(|v| v.is_finite())
            && omega.is_finite();
        let omega = f64::from(if finite {
            omega.clamp(OMEGA[0], OMEGA[1])
        } else {
            OMEGA[1]
        });
        let reach = if reach.is_finite() {
            reach.max(0.0)
        } else {
            0.0
        };
        let ease = NodeEase {
            item,
            slot,
            from: if finite { from } else { to },
            to,
            opacity: if finite { opacity } else { [opacity[1]; 2] },
            left: Spring {
                x0: 1.0,
                v0: 0.0,
                to: 0.0,
                omega,
                t0: epoch,
            },
            reach,
            written_at: 0,
        };
        let now = now_ns();
        let left = ease.left.at(now).0;
        let seen = self
            .item_row(item)
            .is_some_and(|row| self.row_slide_period(row).is_some());
        if !finite || !seen || left < SETTLED {
            self.write_ease(&ease, 0.0);
            return;
        }
        self.write_ease(&ease, left);
        self.shell.eases.list.push(NodeEase {
            written_at: now,
            ..ease
        });
        self.shell.eases.next = Some(now);
    }

    /// Writes an ease's node with `left` of its way to go, and damages its item's box grown by
    /// the ease's reach.
    fn write_ease(&mut self, ease: &NodeEase, left: f64) {
        let (local, opacity) = eased(&ease.from, &ease.to, ease.opacity, left);
        if local.iter().all(|v| v.is_finite()) {
            let Stage { nodes, tables, .. } = self;
            let mut write = |s: u32, v| tables.inners.write(s, v);
            nodes.set_local(ease.slot, local, &mut write);
            nodes.set_opacity(ease.slot, opacity, &mut write);
        }
        if let Some(row) = self.item_row(ease.item) {
            let h = self.shell.placements.half_ext[row as usize];
            let r = ease.reach;
            self.damage_row(
                row,
                &Rect::from_xywh(-r, -r, 2.0 * (h[0] + r), 2.0 * (h[1] + r)),
            );
        }
    }

    /// Steps the eases: each node whose output has refreshed since its last write is written
    /// where its spring has it now, one that arrived is written at its end and forgotten, and
    /// the first step due after this becomes the tick's deadline. Returns whether a node was
    /// written (damage to arm). Called at the end of `on_mail`; one branch while nothing eases.
    pub fn eases_due(&mut self) -> bool {
        if self.shell.eases.list.is_empty() {
            self.shell.eases.next = None;
            return false;
        }
        let now = now_ns();
        let mut wrote = false;
        let mut next: Option<Ns> = None;
        let mut k = 0;
        while k < self.shell.eases.list.len() {
            let e = self.shell.eases.list[k];
            if self.nodes.item_of(e.slot) != Some(e.item) {
                self.shell.eases.list.swap_remove(k);
                self.shell.eases.counts[1] += 1;
                continue;
            }
            let period = self
                .item_row(e.item)
                .and_then(|row| self.row_slide_period(row));
            let left = e.left.at(now).0;
            let (Some(period), true) = (period, left >= SETTLED) else {
                self.shell.eases.list.swap_remove(k);
                self.shell.eases.counts[1] += 1;
                self.write_ease(&e, 0.0);
                wrote = true;
                continue;
            };
            let mut due = e.written_at.saturating_add(period);
            if due <= now {
                self.write_ease(&e, left);
                self.shell.eases.list[k].written_at = now;
                self.shell.eases.counts[0] += 1;
                wrote = true;
                due = now.saturating_add(period);
            }
            next = Some(next.map_or(due, |n| n.min(due)));
            k += 1;
        }
        self.shell.eases.next = next;
        wrote
    }

    /// How many nodes are easing now, and since the start: nodes written by a step, eases ended.
    pub fn node_eases(&self) -> (usize, [u64; 2]) {
        (self.shell.eases.list.len(), self.shell.eases.counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
    const THERE: [f32; 6] = [2.0, 0.0, 0.0, 2.0, 110.0, -30.0];

    #[test]
    fn an_ease_starts_at_its_start_and_ends_at_its_end_exactly() {
        assert_eq!(eased(&THERE, &HERE, [0.0, 1.0], 1.0), (THERE, 0.0));
        assert_eq!(eased(&THERE, &HERE, [0.0, 1.0], 0.0), (HERE, 1.0));
        let (xf, o) = eased(&THERE, &HERE, [0.0, 1.0], 0.5);
        assert_eq!(xf, [1.5, 0.0, 0.0, 1.5, 60.0, -5.0]);
        assert_eq!(o, 0.5);
        assert_eq!(eased(&THERE, &HERE, [0.0, 1.0], 7.0), (THERE, 0.0));
        assert_eq!(eased(&THERE, &HERE, [-1.0, 3.0], -2.0), (HERE, 1.0));
    }

    #[test]
    fn the_spring_is_at_its_start_until_the_epoch_and_done_within_a_second_at_twelve() {
        let left = Spring {
            x0: 1.0,
            v0: 0.0,
            to: 0.0,
            omega: 12.0,
            t0: 1_000_000_000,
        };
        assert_eq!(left.at(500_000_000).0, 1.0);
        assert_eq!(left.at(1_000_000_000).0, 1.0);
        assert!(left.at(1_100_000_000).0 < 1.0);
        assert!(
            left.at(1_700_000_000).0 < 0.0025,
            "{}",
            left.at(1_700_000_000).0
        );
        assert!(left.at(2_000_000_000).0 < SETTLED);
    }

    #[test]
    fn a_forgotten_slot_eases_no_more() {
        let mut eases = Eases::default();
        let left = Spring {
            x0: 1.0,
            v0: 0.0,
            to: 0.0,
            omega: 12.0,
            t0: 0,
        };
        eases.list.push(NodeEase {
            item: 1,
            slot: 7,
            from: THERE,
            to: HERE,
            opacity: [0.0, 1.0],
            left,
            reach: 0.0,
            written_at: 0,
        });
        eases.list.push(NodeEase {
            item: 1,
            slot: 8,
            from: THERE,
            to: HERE,
            opacity: [0.0, 1.0],
            left,
            reach: 0.0,
            written_at: 0,
        });
        eases.forget(7);
        assert_eq!(
            eases.list.iter().map(|e| e.slot).collect::<Vec<_>>(),
            vec![8]
        );
    }
}
