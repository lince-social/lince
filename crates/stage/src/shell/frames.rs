//! Content's one-shot frame callbacks: `ShellRequest::FrameRequest` → `UiEvent::Frame`
//! (DECISIONS.md DS-34).
//!
//! An item that draws what changed outside a turn — a terminal whose emulator wrote — asks for a
//! frame and is woken once, at the display's rate and no faster, while an output shows it at Live
//! (`02c` §7.2 "Terminal": Content reads "at most once per frame tick while Live"; `02f` U1–U2:
//! nothing runs per frame for Content, nothing costs anything for an item nobody sees). It is the
//! native counterpart of a window's frame callback (D-71, D-72).
//!
//! - **Held** while no output shows the item at Live: hidden, below Live on every view, occluded,
//!   on an output that cannot present. A held request wakes nothing and arms nothing; whatever
//!   shows the item again redraws its output, and that frame answers.
//! - **Answered at once** when an output shows the item and has not answered it for its newest
//!   vblank: Content draws now, and its transaction makes the next vblank. Waiting for that vblank
//!   to tell Content would put what it draws a whole period later — on an idle output, the case
//!   of a terminal echoing a key.
//! - Otherwise **answered at that output's next presented vblank**: its flip, or the vblank its
//!   clock composed for and found nothing new to draw. An idle output that shows the item is armed
//!   for that vblank, as a window's frame callback arms it — latched late, never at once — and
//!   composes nothing unless something else changed.
//! - **At most once per vblank**: an answer names a vblank, and the next answer for the same item
//!   names one at least half a period later.
//! - A second request before the answer is the same request. A request for an item that goes
//!   away (a despawned card) is dropped.
//!
//! Costs: nothing while no request is pending (one emptiness test per flip); per pending request
//! and flip, a scan of the visible rows of the views of that output that look at the item's
//! workspace.

use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::{ItemId, UiEvent};
use std::collections::HashMap;

/// Pending frame requests, and the vblank of each item's newest answer.
#[derive(Debug, Default)]
pub struct FrameRequests {
    /// Items asked for and not answered yet, in the order asked; each at most once.
    pending: Vec<ItemId>,
    /// The vblank the newest answer of each item named.
    last: HashMap<ItemId, Ns>,
    /// Update receipts are distinct from pacing requests. No timer or
    /// synthetic vblank can acknowledge an unpresented transaction.
    watches: HashMap<ItemId, std::collections::VecDeque<(u64, u64)>>,
}

impl FrameRequests {
    /// Whether no request waits.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// The requests not answered yet, in the order asked.
    #[cfg(test)]
    pub fn pending(&self) -> &[ItemId] {
        &self.pending
    }

    /// A request for `item`. False when one is already pending: a second request before the
    /// answer is the same request.
    pub fn ask(&mut self, item: ItemId) -> bool {
        if self.pending.contains(&item) {
            return false;
        }
        self.pending.push(item);
        true
    }

    /// Whether an answer naming vblank `time` of an output that presents every `interval` ns
    /// keeps the item at one answer per vblank: `time` must lie at least half a period after the
    /// vblank of its newest answer.
    pub fn allowed(&self, item: ItemId, time: Ns, interval: Ns) -> bool {
        time >= self.next_allowed(item, interval)
    }

    /// The earliest vblank an answer for `item` may name on an output that presents every
    /// `interval` ns (0 for an item never answered).
    pub fn next_allowed(&self, item: ItemId, interval: Ns) -> Ns {
        self.last
            .get(&item)
            .map_or(0, |&t| t.saturating_add(interval / 2))
    }

    /// `item` was answered with vblank `time`.
    pub fn answer(&mut self, item: ItemId, time: Ns) {
        self.pending.retain(|&i| i != item);
        self.last.insert(item, time);
    }

    /// `item` went away: its request is dropped and its history forgotten.
    pub fn forget(&mut self, item: ItemId) {
        self.pending.retain(|&i| i != item);
        self.last.remove(&item);
        self.watches.remove(&item);
    }

    pub(crate) fn watching(&self) -> bool {
        !self.watches.is_empty()
    }

    pub(crate) fn watch(&mut self, item: ItemId, turn: u64, stamp: u64) {
        let pending = self.watches.entry(item).or_default();
        if pending.back().is_some_and(|&(t, _)| t == turn) {
            pending.pop_back();
        }
        // Keep enough for every in-flight presentation and a bounded
        // history for a hidden item. A newer write supersedes an older
        // write that never reached a frame.
        if pending.len() == crate::stage::RECENT_FRAMES {
            pending.pop_front();
        }
        pending.push_back((turn, stamp));
    }

    fn covered(&mut self, item: ItemId, through: u64) -> Option<u64> {
        let pending = self.watches.get_mut(&item)?;
        let mut latest = None;
        while pending.front().is_some_and(|&(turn, _)| turn <= through) {
            latest = pending.pop_front().map(|(_, stamp)| stamp);
        }
        if pending.is_empty() {
            self.watches.remove(&item);
        }
        latest
    }
}

/// The newest vblank at or before `now` on a clock whose vblanks are `last + k · period`.
pub fn vblank_at_or_before(last: Ns, period: Ns, now: Ns) -> Ns {
    let p = period.max(1);
    if now >= last {
        last + (now - last) / p * p
    } else {
        last.saturating_sub((last - now).div_ceil(p) * p)
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::FrameRequest`: answered at once when an output shows `item` at Live and
    /// has not answered it for its newest vblank; else held, and an idle output that shows it is
    /// armed for its next vblank.
    pub(crate) fn request_frame(&mut self, item: ItemId) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        if !self.frames.ask(item) {
            return;
        }
        let now = now_ns();
        let mut shown_on = 0u32;
        for o in 0..self.outputs.len() {
            if !self.frame_shown_on(o, row) {
                continue;
            }
            self.rephase_idle_clock(o);
            let clock = &self.outputs[o].clock;
            let time = vblank_at_or_before(clock.last_vblank, clock.period_ns, now);
            if self.frames.allowed(item, time, clock.period_ns) {
                self.answer_frame(item, o, time);
                return;
            }
            shown_on |= 1 << o;
        }
        for o in 0..self.outputs.len() {
            if shown_on & (1 << o) != 0 {
                let not_before = self
                    .frames
                    .next_allowed(item, self.outputs[o].clock.period_ns);
                self.arm_idle_for_frame(o, not_before);
            }
        }
    }

    /// Called only for a presentation with known transaction coverage, never
    /// for a pacing tick or a discarded frame. A newer turn can still be
    /// awaiting its own flip while this one is on screen.
    pub(crate) fn turn_presented(&mut self, o: usize, through: u64, time: Ns) {
        let waiting: Vec<_> = self.frames.watches.keys().copied().collect();
        for item in waiting {
            let Some(row) = self.item_row(item) else {
                self.frames.forget(item);
                continue;
            };
            if self.frame_shown_on(o, row)
                && let Some(stamp) = self.frames.covered(item, through)
            {
                self.send_ui(UiEvent::Presented { item, stamp, time });
            }
        }
    }

    /// Output `o` presented vblank `time`: a frame flipped, or its clock composed for that vblank
    /// and found nothing new to draw. Answers the requests of the items it shows at Live.
    pub(crate) fn frames_presented(&mut self, o: usize, time: Ns) {
        if self.frames.is_empty() {
            return;
        }
        let interval = self.outputs[o].clock.period_ns;
        let mut tick: Option<Ns> = None;
        let mut k = 0;
        while k < self.frames.pending.len() {
            let item = self.frames.pending[k];
            let Some(row) = self.item_row(item) else {
                self.frames.forget(item);
                continue;
            };
            if self.frame_shown_on(o, row) {
                if self.frames.allowed(item, time, interval) {
                    self.answer_frame(item, o, time);
                    continue;
                }
                let not_before = self.frames.next_allowed(item, interval);
                tick = Some(tick.map_or(not_before, |t| t.min(not_before)));
            }
            k += 1;
        }
        if let Some(not_before) = tick {
            self.arm_idle_for_frame(o, not_before);
        }
    }

    fn answer_frame(&mut self, item: ItemId, o: usize, time: Ns) {
        let interval = self.outputs[o].clock.period_ns;
        self.frames.answer(item, time);
        self.send_ui(UiEvent::Frame {
            item,
            output: o as u8,
            time,
            interval,
        });
    }

    /// Whether output `o` shows row `row` at Live: it can present, the row is not hidden, and a
    /// view of the output listed it at Live, not occluded, when it last classified its rows (the
    /// rule of a window's frame callbacks, D-72: the list includes the fat margin around the
    /// viewport, so what is about to scroll in is current when it does).
    fn frame_shown_on(&self, o: usize, row: Row) -> bool {
        if !self.presentable(o) {
            return false;
        }
        let pl = &self.shell.placements;
        if pl.flags[row as usize] & pl_flags::HIDDEN != 0 {
            return false;
        }
        let ws = pl.workspace[row as usize];
        self.outputs[o].views.iter().any(|&v| {
            let view = &self.shell.views[v as usize];
            view.workspace == ws
                && (self.is_spatial(v) || view.level_of(row) == Lod::Live)
                && view
                    .visible
                    .iter()
                    .any(|r| r.row == row && r.lod == Lod::Live && !r.occluded)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Ns = 16_666_667;

    #[test]
    fn only_a_presented_turn_can_acknowledge_its_latest_update() {
        let mut frames = FrameRequests::default();
        frames.watch(5, 8, 11);
        frames.watch(5, 8, 12);
        frames.watch(5, 10, 13);
        frames.answer(5, P);
        assert_eq!(frames.covered(5, 7), None);
        assert_eq!(frames.covered(5, 9), Some(12));
        assert_eq!(frames.covered(5, 9), None);
        assert_eq!(frames.covered(5, 10), Some(13));
        assert!(!frames.watching());
        frames.watch(5, 15, 14);
        frames.forget(5);
        assert_eq!(frames.covered(5, 20), None);
    }

    #[test]
    fn a_second_request_before_the_answer_is_the_same_request() {
        let mut f = FrameRequests::default();
        assert!(f.ask(7));
        assert!(!f.ask(7));
        assert_eq!(f.pending(), &[7]);
        f.answer(7, 100 * P);
        assert!(f.is_empty());
        assert!(f.ask(7), "after the answer, a request is a new one");
    }

    #[test]
    fn an_item_is_answered_at_most_once_per_vblank() {
        let mut f = FrameRequests::default();
        assert!(f.allowed(3, 0, P), "never answered: any vblank");
        f.answer(3, 10 * P);
        assert!(!f.allowed(3, 10 * P, P), "the same vblank");
        assert!(
            !f.allowed(3, 10 * P + P / 3, P),
            "jitter of the same vblank"
        );
        assert!(f.allowed(3, 11 * P, P), "the next vblank");
        assert!(f.allowed(4, 10 * P, P), "per item");
        assert_eq!(f.next_allowed(3, P), 10 * P + P / 2);
        assert_eq!(f.next_allowed(4, P), 0);
    }

    #[test]
    fn a_forgotten_item_has_no_request_and_no_history() {
        let mut f = FrameRequests::default();
        f.answer(5, 10 * P);
        f.ask(5);
        f.ask(6);
        f.forget(5);
        assert_eq!(f.pending(), &[6]);
        assert!(f.allowed(5, 10 * P, P));
    }

    #[test]
    fn the_newest_vblank_at_or_before_now() {
        assert_eq!(vblank_at_or_before(1_000, 100, 1_000), 1_000);
        assert_eq!(vblank_at_or_before(1_000, 100, 1_099), 1_000);
        assert_eq!(vblank_at_or_before(1_000, 100, 1_100), 1_100);
        assert_eq!(vblank_at_or_before(1_000, 100, 1_250), 1_200);
        assert_eq!(vblank_at_or_before(1_000, 100, 950), 900);
        assert_eq!(vblank_at_or_before(1_000, 100, 900), 900);
        assert_eq!(vblank_at_or_before(50, 100, 10), 0);
    }
}
