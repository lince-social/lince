//! Input-to-frame latency, split by stage (design: `02f` Part 17 "causality"; the owner's
//! priority of 24 November: every frame on time, the shortest way from input to light).
//!
//! Every input the Stage reacts to visibly is traced: when it happened at its device, when the
//! Stage read it, when its reaction was applied (a pan, a zoom, a move: the Stage's alone) or
//! routed to Content, and — for input Content answers (a press on a native control, a key into a
//! field) — when the transaction that covers it was applied. The frame that first shows it is
//! found afterwards from the output's frame records: the first frame latched after a Stage-only
//! reaction, or the first frame whose transactions cover the input's sequence (C12.1, `Txn::
//! covers_input`). The split:
//!
//! ```text
//! device → Stage          t_stage − t_dev
//! Stage → Content → back  t_answered − t_routed            (0 for a Stage-only reaction)
//! wait for the latch      t_latch − (t_answered or t_routed)
//! compose                 t_submitted − t_latch
//! submit → flip           t_flip − t_submitted
//! ```

use crate::measure::{FrameRec, InputClass, InputSeq};
use crate::time::Ns;

/// One input on its way to the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputTrace {
    pub seq: InputSeq,
    pub class: InputClass,
    /// The reaction is the Stage's alone: the next frame latched shows it.
    pub stage_only: bool,
    /// The output whose frames show it.
    pub output: u8,
    pub t_dev: Ns,
    pub t_stage: Ns,
    /// The reaction applied (Stage-only) or the event pushed to Content.
    pub t_routed: Ns,
    /// The transaction covering it applied; 0 until then, and for a Stage-only reaction.
    pub t_answered: Ns,
}

/// Where an input's time went, ns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatencySplit {
    pub device_to_stage: Ns,
    pub content_round_trip: Ns,
    pub wait_for_latch: Ns,
    pub compose: Ns,
    pub submit_to_flip: Ns,
    /// `t_flip − t_dev`.
    pub total: Ns,
    /// The frame that showed it.
    pub frame: u64,
}

impl InputTrace {
    /// The split, against one output's frame records oldest first (`None` while no frame that
    /// shows it has flipped, or Content has not answered).
    pub fn split(&self, recs: &[FrameRec]) -> Option<LatencySplit> {
        let k = if self.stage_only {
            recs.partition_point(|r| r.t_latch < self.t_routed)
        } else {
            if self.t_answered == 0 {
                return None;
            }
            recs.partition_point(|r| r.covers_input < self.seq)
        };
        let f = recs.get(k..)?.iter().find(|r| r.t_flip != 0)?;
        let ready = if self.stage_only {
            self.t_routed
        } else {
            self.t_answered
        };
        Some(LatencySplit {
            device_to_stage: self.t_stage.saturating_sub(self.t_dev),
            content_round_trip: if self.stage_only {
                0
            } else {
                self.t_answered.saturating_sub(self.t_routed)
            },
            wait_for_latch: f.t_latch.saturating_sub(ready),
            compose: f.t_submitted.saturating_sub(f.t_latch),
            submit_to_flip: f.t_flip.saturating_sub(f.t_submitted),
            total: f.t_flip.saturating_sub(self.t_dev),
            frame: f.serial,
        })
    }
}

/// Traces kept, newest last.
pub const TRACES: usize = 8192;

/// Every traced input with its split, once a frame that shows it has flipped.
pub type Traced = Vec<(InputTrace, Option<LatencySplit>)>;

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(serial: u64, covers: InputSeq, t_latch: Ns, t_submitted: Ns, t_flip: Ns) -> FrameRec {
        FrameRec {
            serial,
            covers_input: covers,
            t_latch,
            t_submitted,
            t_flip,
            ..FrameRec::default()
        }
    }

    #[test]
    fn a_stage_reaction_is_shown_by_the_next_frame_latched_and_contents_by_the_first_that_covers_it()
     {
        let recs = [
            frame(1, 0, 100, 150, 400),
            frame(2, 0, 500, 560, 800),
            frame(3, 7, 900, 950, 1200),
        ];
        let pan = InputTrace {
            seq: 5,
            class: InputClass::Motion,
            stage_only: true,
            output: 0,
            t_dev: 250,
            t_stage: 280,
            t_routed: 300,
            t_answered: 0,
        };
        assert_eq!(
            pan.split(&recs),
            Some(LatencySplit {
                device_to_stage: 30,
                content_round_trip: 0,
                wait_for_latch: 200,
                compose: 60,
                submit_to_flip: 240,
                total: 550,
                frame: 2
            })
        );
        let press = InputTrace {
            seq: 7,
            class: InputClass::Button,
            stage_only: false,
            output: 0,
            t_dev: 300,
            t_stage: 310,
            t_routed: 320,
            t_answered: 700,
        };
        assert_eq!(
            press
                .split(&recs)
                .map(|s| (s.frame, s.content_round_trip, s.wait_for_latch, s.total)),
            Some((3, 380, 200, 900))
        );
        assert_eq!(
            InputTrace {
                t_answered: 0,
                ..press
            }
            .split(&recs),
            None
        );
        assert_eq!(
            InputTrace {
                t_routed: 1000,
                ..pan
            }
            .split(&recs),
            None
        );
    }
}
