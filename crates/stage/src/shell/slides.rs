//! Placements that slide to their places (`AnchoredLayout::slide`, the Time Castle's cards
//! settling beside their points; DECISIONS.md DS-122).
//!
//! A slide is two critically damped springs in closed form, one per axis, from where the
//! placement is to where it belongs ([`crate::input::camera::Spring`], the camera's). The Stage
//! writes the placement's root where the springs are *now* — computed from the clock each time,
//! never accumulated, so a skipped step loses nothing — and it does so the way it turns a dial
//! (`shell/spin.rs`, DS-94), with no code in the frame path:
//!
//! - **Stepped at the end of `on_mail`** ([`Stage::row_slides_due`]), at most once per refresh of
//!   the fastest output that shows the placement's workspace. The next step is one more deadline
//!   of the input tick's (`Stage::input_deadline`): no timer of its own. A write is one root
//!   record and the damage of the old and the new box, like a pointer's drag.
//! - **Nothing at rest.** A slide within [`SETTLED`] of its place writes the place itself and is
//!   gone; with no slide the look is one branch.
//! - **Nothing while unseen.** A placement that is hidden, or whose workspace no presentable
//!   output shows, takes its place at once: there is nothing to watch.
//! - **A place that changes on the way** retargets the springs with the value and the speed they
//!   have ([`Stage::slide_row_to`]); **an owner that moves or turns** carries its sliding cards
//!   with it ([`Stage::ride_row_to`]: the springs are shifted by as much as the place moved).
//! - **The pointer wins:** a placement the user picks up stops sliding.
//!
//! What it is not: Dynamics. Nothing collides and nothing is a body; the places come from the
//! owner's arrangement (`shell::arrange::anchored`), which already keeps the cards apart.

use crate::host::Host;
use crate::input::camera::Spring;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use crate::time::{Ns, now_ns};

/// ω of a placement's slide: 300 units settle in about a third of a second (the camera's focus
/// slide is 18.8; a card is watched while it moves, so it goes a little slower).
pub const SLIDE_OMEGA: f64 = 12.0;
/// Within this many world units of its place (and as slow), a slide is done.
pub const SETTLED: f64 = 0.25;
/// A place nearer than this is taken at once: no slide for a step nobody would see.
pub const MIN_TRAVEL: f64 = 1.0;

/// One placement on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowSlide {
    pub row: Row,
    /// What the row showed when the slide began: a row given to something else since is left.
    content: ContentRef,
    x: Spring,
    y: Spring,
    /// When its root was last written for the slide (0: not yet).
    written_at: Ns,
}

impl RowSlide {
    /// Where the slide ends.
    pub fn to(&self) -> [f64; 2] {
        [self.x.to, self.y.to]
    }
}

/// The placements that slide.
#[derive(Debug, Default)]
pub(crate) struct RowSlides {
    pub list: Vec<RowSlide>,
    /// When the next step is due.
    pub next: Option<Ns>,
    /// An owner is being moved or turned: its cards ride with it instead of sliding after it
    /// (set round the placing by `stage/cards.rs`).
    pub riding: bool,
    /// Roots written by a step, and slides ended.
    pub counts: [u64; 2],
}

/// The springs of a slide from `from` to `to` starting at `t`, at rest.
fn springs(from: [f64; 2], to: [f64; 2], t: Ns) -> (Spring, Spring) {
    (
        Spring {
            x0: from[0],
            v0: 0.0,
            to: to[0],
            omega: SLIDE_OMEGA,
            t0: t,
        },
        Spring {
            x0: from[1],
            v0: 0.0,
            to: to[1],
            omega: SLIDE_OMEGA,
            t0: t,
        },
    )
}

/// `s` carried `d` further: the same motion, everywhere `d` along.
fn shifted(s: &Spring, d: f64) -> Spring {
    Spring {
        x0: s.x0 + d,
        to: s.to + d,
        ..*s
    }
}

impl<H: Host> Stage<H> {
    /// Puts `row`'s centre at (x, y) now.
    fn put_row(&mut self, row: Row, x: f64, y: f64) {
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => self.move_item(item, x, y),
            _ => self.move_row(row, x, y),
        }
    }

    /// The shortest refresh period among the presentable outputs that show `row`'s workspace, if
    /// the row is there to be seen. (Also the cadence of a node's ease, DS-131.)
    pub(crate) fn row_slide_period(&self, row: Row) -> Option<Ns> {
        let i = row as usize;
        let pl = &self.shell.placements;
        if i >= pl.flags.len() || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
            return None;
        }
        let ws = self.shell.workspaces.get(pl.workspace[i] as usize)?;
        ws.shown_by
            .iter()
            .map(|&v| self.shell.views[v as usize].output as usize)
            .filter(|&o| self.presentable(o))
            .map(|o| self.outputs[o].clock.period_ns.max(1_000_000))
            .min()
    }

    /// `row` goes to `to` (its centre, world units) by sliding there: from where it is, or, when
    /// it is sliding already, on from where its slide has it, as fast as it goes. It is there at
    /// once when it is not to be seen or `to` is less than [`MIN_TRAVEL`] away.
    pub(crate) fn slide_row_to(&mut self, row: Row, to: [f64; 2]) {
        if row >= self.shell.placements.len() || !to[0].is_finite() || !to[1].is_finite() {
            return;
        }
        let now = now_ns();
        if let Some(s) = self.shell.slides.list.iter_mut().find(|s| s.row == row) {
            if s.to() != to {
                s.x = s.x.retarget(now, to[0]);
                s.y = s.y.retarget(now, to[1]);
                self.shell.slides.next = Some(now);
            }
            return;
        }
        let at = self.shell.placements.resolved[row as usize].pos;
        let d = [to[0] - at[0], to[1] - at[1]];
        if d[0] * d[0] + d[1] * d[1] < MIN_TRAVEL * MIN_TRAVEL
            || self.row_slide_period(row).is_none()
        {
            self.put_row(row, to[0], to[1]);
            return;
        }
        let (x, y) = springs([at[0], at[1]], to, now);
        let content = self.shell.placements.content[row as usize];
        self.shell.slides.list.push(RowSlide {
            row,
            content,
            x,
            y,
            written_at: 0,
        });
        self.shell.slides.next = Some(now);
    }

    /// `row`'s place is `to` now because what it belongs to moved or turned: it is put there at
    /// once — or, while it slides, its slide is carried as far as its place moved, and it is put
    /// where the slide has it.
    pub(crate) fn ride_row_to(&mut self, row: Row, to: [f64; 2]) {
        if row >= self.shell.placements.len() || !to[0].is_finite() || !to[1].is_finite() {
            return;
        }
        let Some(k) = self.shell.slides.list.iter().position(|s| s.row == row) else {
            self.put_row(row, to[0], to[1]);
            return;
        };
        let now = now_ns();
        let s = &mut self.shell.slides.list[k];
        let d = [to[0] - s.x.to, to[1] - s.y.to];
        s.x = shifted(&s.x, d[0]);
        s.y = shifted(&s.y, d[1]);
        s.written_at = now;
        let (x, y) = (s.x.at(now).0, s.y.at(now).0);
        self.put_row(row, x, y);
    }

    /// `row` slides no more and stays where it is (the user picked it up, it is laid out by
    /// something else now).
    pub(crate) fn stop_row_slide(&mut self, row: Row) {
        if !self.shell.slides.list.is_empty() {
            self.shell.slides.list.retain(|s| s.row != row);
        }
    }

    /// Whether `row` is sliding to a place.
    pub fn row_sliding(&self, row: Row) -> bool {
        self.shell.slides.list.iter().any(|s| s.row == row)
    }

    /// Steps the slides: each placement whose output has refreshed since its last write is put
    /// where its springs are now, one that arrived is put at its place and forgotten, and the
    /// first step due after this becomes the tick's deadline. Returns whether a root was written
    /// (damage to arm). Called at the end of `on_mail`; one branch while nothing slides.
    pub fn row_slides_due(&mut self) -> bool {
        if self.shell.slides.list.is_empty() {
            self.shell.slides.next = None;
            return false;
        }
        let now = now_ns();
        let held = match self.seat.grab {
            Grab::Move { row, .. } | Grab::Resize { row, .. } => Some(row),
            _ => None,
        };
        let mut wrote = false;
        let mut next: Option<Ns> = None;
        let mut k = 0;
        while k < self.shell.slides.list.len() {
            let s = self.shell.slides.list[k];
            let i = s.row as usize;
            let pl = &self.shell.placements;
            let left = i >= pl.flags.len()
                || pl.flags[i] & pl_flags::REMOVED != 0
                || pl.content[i] != s.content
                || held == Some(s.row)
                || self.seat.moving.iter().any(|m| m.0 == s.row);
            if left {
                self.shell.slides.list.swap_remove(k);
                self.shell.slides.counts[1] += 1;
                continue;
            }
            let to = s.to();
            let period = self.row_slide_period(s.row);
            let arrived = s.x.settled(now, SETTLED) && s.y.settled(now, SETTLED);
            let (Some(period), false) = (period, arrived) else {
                self.shell.slides.list.swap_remove(k);
                self.shell.slides.counts[1] += 1;
                let at = self.shell.placements.resolved[i].pos;
                if at[0] != to[0] || at[1] != to[1] {
                    self.put_row(s.row, to[0], to[1]);
                    wrote = true;
                }
                continue;
            };
            let mut due = s.written_at.saturating_add(period);
            if s.written_at == 0 || due <= now {
                let (x, y) = (s.x.at(now).0, s.y.at(now).0);
                self.put_row(s.row, x, y);
                self.shell.slides.list[k].written_at = now;
                self.shell.slides.counts[0] += 1;
                wrote = true;
                due = now.saturating_add(period);
            }
            next = Some(next.map_or(due, |n| n.min(due)));
            k += 1;
        }
        self.shell.slides.next = next;
        wrote
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_starts_where_the_row_is_and_ends_at_its_place() {
        let (x, y) = springs([10.0, -4.0], [310.0, 96.0], 1_000);
        assert_eq!((x.at(1_000).0, y.at(1_000).0), (10.0, -4.0));
        let t = 1_000 + 900_000_000;
        assert!(
            x.settled(t, SETTLED) && y.settled(t, SETTLED),
            "{:?} {:?}",
            x.at(t),
            y.at(t)
        );
        assert!(!x.settled(1_000 + 100_000_000, SETTLED));
    }

    #[test]
    fn a_carried_slide_is_the_same_motion_further_along() {
        let (x, _) = springs([0.0, 0.0], [100.0, 0.0], 0);
        let moved = shifted(&x, 40.0);
        for t in [0, 50_000_000, 200_000_000, 900_000_000] {
            let (a, va) = x.at(t);
            let (b, vb) = moved.at(t);
            assert!(
                (b - a - 40.0).abs() < 1e-9 && (vb - va).abs() < 1e-9,
                "at {t}: {a} {b}"
            );
        }
        assert_eq!(moved.to, 140.0);
    }
}
