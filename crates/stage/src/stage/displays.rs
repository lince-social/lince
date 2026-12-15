//! A whole display arrangement tried at once, and a display's saved choices taken while the
//! Stage runs (DS-133; the old display page's Test, Preview, Keep and Revert).
//!
//! **Nothing changes what a display shows without a deadline.** A display turned off or on, a
//! display's mode, its picture turned, and any arrangement of several displays change only
//! inside a trial: [`Stage::try_arrangement`] arms one deadline for all of it *before* the host
//! is asked for the first change, and the Stage's own tick puts every display back as it was
//! unless [`Stage::keep_arrangement`] came in time — whatever the displays then show or fail to
//! show, and whether or not the page that asked is still reachable. A change that the host
//! refuses in the middle puts back at once what was changed before it. One trial at a time, a
//! single display's mode trial (DS-126) included.
//!
//! **Never the last display.** An arrangement that leaves no display on is refused before
//! anything is asked ([`plan`]); a display is turned on before any other change is made and
//! turned off after every other, so no step in between leaves none on either.
//!
//! **What needs no trial.** A display's scale, its place among the displays and adaptive sync
//! are the user's saved choices: the host takes each without setting a mode — it relays out,
//! or checks the change with the display hardware first and leaves everything as it was when
//! that refuses — so [`Stage::set_output_saved`] gives them to the host directly. Inside an
//! arrangement they are part of the trial like the rest and go back with it.
//!
//! A host that changes no display (a window in another desktop) answers
//! [`Host::output_state`] with nothing, and every call here says so.

use crate::host::magnify::QuarterTurn;
use crate::host::{Host, OutputChange, OutputMode, OutputState};
use crate::stage::Stage;
use crate::stage::input::MODE_TRIAL_NS;
use crate::time::{NS_PER_SEC, Ns, now_ns};

/// How long a previewed arrangement is shown before every display goes back by itself: the time
/// of a single mode's trial.
pub const ARRANGEMENT_TRIAL_NS: u64 = MODE_TRIAL_NS;

/// What a host that changes no display is told.
const NO_HOST: &str = "This display host changes no display: the displays belong to the desktop that shows this window.";
/// What a second trial is told.
const BUSY: &str = "A display change is being tried: keep it or revert it first.";

/// What one display is asked to show in an arrangement (the old display page's
/// `OutputSettings`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputAsk {
    pub output: usize,
    /// On, or turned off. What else is asked of a display that is off is not looked at.
    pub enabled: bool,
    /// Width and height in device px and the rate in mHz (`None`: the fastest at that size);
    /// `None`: the mode it shows.
    pub mode: Option<(u32, u32, Option<u32>)>,
    /// Device px per logical px, 0.5 to 4.
    pub scale: f32,
    /// Its top-left corner among the displays, logical px; `None`: side by side.
    pub position: Option<[i32; 2]>,
    /// `None`: on where the display can.
    pub adaptive_sync: Option<bool>,
    pub rotation: QuarterTurn,
}

/// One change asked of the host: a step of an arrangement, or of putting one back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    /// Width, height, refresh in mHz.
    Mode {
        output: usize,
        mode: [u32; 3],
    },
    Change {
        output: usize,
        change: OutputChange,
    },
}

/// An arrangement being tried.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrangementTrial {
    /// What puts each change back, in the order the changes were made: undone from the end.
    pub undo: Vec<Step>,
    /// A retry after a partial rollback must never be accepted as a preview.
    reverting: bool,
    /// Distinct even for two identical trials in one virtual clock tick.
    generation: u64,
    /// When everything goes back unless kept.
    pub deadline: Ns,
}

/// The steps that show `asks`, each with the step that puts it back: displays turned on first,
/// then modes, scales, places, adaptive sync and turns, displays turned off last. `states` is
/// every output's state by its index (`None`: the host changes none), `modes` an output's
/// offered modes. `Err` says which rule the arrangement breaks; nothing was asked of the host.
pub(crate) fn plan(
    asks: &[OutputAsk],
    states: &[Option<OutputState>],
    modes: impl Fn(usize) -> Vec<OutputMode>,
) -> Result<Vec<(Step, Step)>, String> {
    let change = |output: usize, to: OutputChange, back: OutputChange| {
        (
            Step::Change { output, change: to },
            Step::Change {
                output,
                change: back,
            },
        )
    };
    let (mut on, mut rest, mut off) = (Vec::new(), Vec::new(), Vec::new());
    for (i, ask) in asks.iter().enumerate() {
        let o = ask.output;
        let Some(state) = states.get(o) else {
            return Err("A display of the arrangement is not connected.".into());
        };
        let Some(state) = state else {
            return Err(NO_HOST.into());
        };
        if asks[..i].iter().any(|a| a.output == o) {
            return Err("A display is named twice in the arrangement.".into());
        }
        if ask.enabled != state.enabled {
            let pair = change(
                o,
                OutputChange::Enabled(ask.enabled),
                OutputChange::Enabled(state.enabled),
            );
            if ask.enabled {
                on.push(pair)
            } else {
                off.push(pair)
            }
        }
        if !ask.enabled {
            continue;
        }
        if !(ask.scale.is_finite() && (0.5..=4.0).contains(&ask.scale)) {
            return Err("A display's scale is a number from 0.5 to 4.".into());
        }
        if ask
            .position
            .is_some_and(|p| p.iter().any(|v| !(-16_384..=16_384).contains(v)))
        {
            return Err("A display's position is between -16384 and 16384.".into());
        }
        if let Some((width, height, rate)) = ask.mode {
            if !state.enabled {
                return Err("A display that is off lists no modes: preview it turned on first, then choose its mode.".into());
            }
            let offered = modes(o);
            let Some(before) = offered.iter().find(|m| m.current).copied() else {
                return Err("This display host sets no display mode.".into());
            };
            let nearest = |m: &&OutputMode| match rate {
                Some(rate) => m.refresh_mhz.abs_diff(rate),
                None => u32::MAX - m.refresh_mhz,
            };
            let Some(wanted) = offered
                .iter()
                .filter(|m| m.width == width && m.height == height)
                .min_by_key(nearest)
                .copied()
            else {
                return Err(format!(
                    "Display {} offers no {width}×{height} mode.",
                    o + 1
                ));
            };
            if !wanted.current {
                rest.push((
                    Step::Mode {
                        output: o,
                        mode: [wanted.width, wanted.height, wanted.refresh_mhz],
                    },
                    Step::Mode {
                        output: o,
                        mode: [before.width, before.height, before.refresh_mhz],
                    },
                ));
            }
        }
        if ask.scale != state.scale {
            rest.push(change(
                o,
                OutputChange::Scale(ask.scale),
                OutputChange::Scale(state.scale),
            ));
        }
        if ask.position != state.position {
            rest.push(change(
                o,
                OutputChange::Position(ask.position),
                OutputChange::Position(state.position),
            ));
        }
        if !state.enabled {
            continue;
        }
        let sync = ask.adaptive_sync.unwrap_or(true) && state.adaptive_sync_capable;
        if sync != state.adaptive_sync {
            rest.push(change(
                o,
                OutputChange::AdaptiveSync(sync),
                OutputChange::AdaptiveSync(state.adaptive_sync),
            ));
        }
        if ask.rotation != state.rotation {
            rest.push(change(
                o,
                OutputChange::Rotation(ask.rotation),
                OutputChange::Rotation(state.rotation),
            ));
        }
    }
    let stays_on = |o: usize| match asks.iter().find(|a| a.output == o) {
        Some(ask) => ask.enabled,
        None => states[o].is_some_and(|s| s.enabled),
    };
    if !(0..states.len()).any(stays_on) {
        return Err(
            "At least one display stays on: the last display that is on cannot be turned off."
                .into(),
        );
    }
    on.append(&mut rest);
    on.append(&mut off);
    Ok(on)
}

impl<H: Host> Stage<H> {
    /// What output `o` shows beyond its description (`Host::output_state`); `None` from a host
    /// that changes no display.
    pub fn output_state(&self, o: usize) -> Option<OutputState> {
        self.host.output_state(o)
    }

    /// The steps of an arrangement against what the host says now.
    fn plan_arrangement(&self, asks: &[OutputAsk]) -> Result<Vec<(Step, Step)>, String> {
        let states: Vec<Option<OutputState>> = (0..self.host.outputs().len())
            .map(|o| self.host.output_state(o))
            .collect();
        plan(asks, &states, |o| self.host.output_modes(o))
    }

    /// One step, asked of the host.
    fn display_step(&mut self, step: Step) -> Result<(), String> {
        match step {
            Step::Mode {
                output,
                mode: [width, height, refresh_mhz],
            } => self
                .host
                .set_output_mode(output, width, height, refresh_mhz),
            Step::Change { output, change } => self.host.change_output(output, change),
        }
    }

    /// "Test": whether `asks` could be shown — the checks a preview makes before it asks the
    /// host anything — and how many changes it would make. No display changes.
    pub fn test_arrangement(&self, asks: &[OutputAsk]) -> Result<usize, String> {
        self.plan_arrangement(asks).map(|steps| steps.len())
    }

    /// "Preview": shows `asks` on every display at once for [`ARRANGEMENT_TRIAL_NS`], then puts
    /// every display back as it was unless [`Stage::keep_arrangement`] came first. The deadline
    /// is armed before the host is asked for the first change. A change the host refuses puts
    /// back at once what was changed before it, and its reason is the answer. How many changes
    /// were made.
    pub fn try_arrangement(&mut self, asks: &[OutputAsk]) -> Result<usize, String> {
        if self.seat.mode_trial.is_some() || self.seat.arrangement_trial.is_some() {
            return Err(BUSY.into());
        }
        let steps = self.plan_arrangement(asks)?;
        if steps.is_empty() {
            return Err("The displays show this arrangement already.".into());
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.seat.arrangement_trial = Some(ArrangementTrial {
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            undo: Vec::with_capacity(steps.len()),
            reverting: false,
            deadline: now_ns().saturating_add(ARRANGEMENT_TRIAL_NS),
        });
        for &(step, back) in &steps {
            if let Some(trial) = self.seat.arrangement_trial.as_mut() {
                trial.undo.push(back);
            }
            if let Err(why) = self.display_step(step) {
                if let Some(trial) = self.seat.arrangement_trial.as_mut() {
                    trial.undo.pop();
                }
                let _ = self.revert_arrangement();
                return Err(why);
            }
        }
        Ok(steps.len())
    }

    /// When the arrangement being tried goes back, if one is.
    pub fn arrangement_trial(&self) -> Option<Ns> {
        self.seat.arrangement_trial.as_ref().map(|t| t.deadline)
    }

    /// "Keep": the deadline is disarmed and the displays stay as they are. Whether an
    /// arrangement was being tried.
    pub fn keep_arrangement(&mut self) -> bool {
        // A queued confirmation can run before the next tick after expiry.
        self.arrangement_trial_tick(now_ns());
        if self.seat.arrangement_trial.as_ref().is_some_and(|t| t.reverting) {
            return false;
        }
        self.seat.arrangement_trial.take().is_some()
    }

    /// Only a complete and unexpired preview can receive confirmation.
    pub fn confirmable_arrangement(&self) -> Option<(u64,Ns)> {
        self.seat.arrangement_trial.as_ref()
            .filter(|t| !t.reverting && now_ns() < t.deadline)
            .map(|t| (t.generation,t.deadline))
    }

    /// "Revert": puts every display back as it was before the trial, now, newest change first.
    /// `Ok(false)`: no arrangement was being tried. Every step is asked; those the host refuses
    /// stay in the trial and are asked again a second later, until all are back.
    pub fn revert_arrangement(&mut self) -> Result<bool, String> {
        let Some(mut trial) = self.seat.arrangement_trial.take() else {
            return Ok(false);
        };
        let (mut refused, mut reason) = (Vec::new(), None);
        while let Some(step) = trial.undo.pop() {
            if let Err(why) = self.display_step(step) {
                refused.push(step);
                if reason.is_none() {
                    reason = Some(why);
                }
            }
        }
        match reason {
            None => Ok(true),
            Some(why) => {
                refused.reverse();
                self.seat.arrangement_trial = Some(ArrangementTrial {
                    undo: refused,
                    reverting: true,
                    generation: trial.generation,
                    deadline: now_ns().saturating_add(NS_PER_SEC),
                });
                Err(why)
            }
        }
    }

    /// An arrangement tried past its deadline goes back (DS-133). One comparison a turn while
    /// none is tried.
    pub(crate) fn arrangement_trial_tick(&mut self, now: Ns) {
        if self
            .seat
            .arrangement_trial
            .as_ref()
            .is_some_and(|t| now >= t.deadline)
        {
            let _ = self.revert_arrangement();
        }
    }

    /// Gives the host a saved choice of output `o` while it runs: its scale, its place among
    /// the displays, or adaptive sync. A display turned off or on and a turned picture are
    /// refused here: they change only inside a trial ([`Stage::try_arrangement`]). Refused
    /// while a trial is on, whose end would put an older value back over this one.
    pub fn set_output_saved(&mut self, o: usize, change: OutputChange) -> Result<(), String> {
        if change.needs_trial() {
            return Err("A display is turned off or on, and its picture is turned, only in a previewed arrangement.".into());
        }
        if self.seat.mode_trial.is_some() || self.seat.arrangement_trial.is_some() {
            return Err(BUSY.into());
        }
        if self.host.output_state(o).is_none() {
            return Err(NO_HOST.into());
        }
        self.host.change_output(o, change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(enabled: bool) -> Option<OutputState> {
        Some(OutputState {
            enabled,
            scale: 1.0,
            position: None,
            adaptive_sync: false,
            adaptive_sync_capable: false,
            rotation: QuarterTurn::Normal,
        })
    }

    fn ask(output: usize, enabled: bool) -> OutputAsk {
        OutputAsk {
            output,
            enabled,
            mode: None,
            scale: 1.0,
            position: None,
            adaptive_sync: None,
            rotation: QuarterTurn::Normal,
        }
    }

    fn modes(_: usize) -> Vec<OutputMode> {
        vec![
            OutputMode {
                width: 1920,
                height: 1080,
                refresh_mhz: 60_000,
                preferred: true,
                current: true,
            },
            OutputMode {
                width: 1280,
                height: 720,
                refresh_mhz: 60_000,
                preferred: false,
                current: false,
            },
            OutputMode {
                width: 1280,
                height: 720,
                refresh_mhz: 50_000,
                preferred: false,
                current: false,
            },
        ]
    }

    #[test]
    fn the_last_display_that_is_on_is_never_turned_off() {
        assert!(plan(&[ask(0, false)], &[state(true)], modes).is_err());
        assert!(plan(&[ask(0, false)], &[state(true), state(false)], modes).is_err());
        assert!(
            plan(
                &[ask(0, false), ask(1, false)],
                &[state(true), state(true)],
                modes
            )
            .is_err()
        );
        assert_eq!(
            plan(&[ask(0, false)], &[state(true), state(true)], modes).map(|s| s.len()),
            Ok(1)
        );
        assert_eq!(
            plan(
                &[ask(0, false), ask(1, true)],
                &[state(true), state(false)],
                modes
            )
            .map(|s| s.len()),
            Ok(2)
        );
    }

    #[test]
    fn a_display_is_turned_on_before_any_other_change_and_off_after_every_other() {
        let mut second = ask(1, true);
        second.scale = 2.0;
        let steps = plan(
            &[ask(0, false), second, ask(2, true)],
            &[state(true), state(true), state(false)],
            modes,
        )
        .unwrap_or_default();
        let made: Vec<Step> = steps.iter().map(|(step, _)| *step).collect();
        assert_eq!(
            made,
            vec![
                Step::Change {
                    output: 2,
                    change: OutputChange::Enabled(true)
                },
                Step::Change {
                    output: 1,
                    change: OutputChange::Scale(2.0)
                },
                Step::Change {
                    output: 0,
                    change: OutputChange::Enabled(false)
                },
            ]
        );
        assert_eq!(
            steps[1].1,
            Step::Change {
                output: 1,
                change: OutputChange::Scale(1.0)
            }
        );
        assert_eq!(
            steps[2].1,
            Step::Change {
                output: 0,
                change: OutputChange::Enabled(true)
            }
        );
    }

    #[test]
    fn a_mode_is_one_the_display_offers_and_the_shown_one_is_no_change() {
        let mut same = ask(0, true);
        same.mode = Some((1920, 1080, None));
        assert_eq!(plan(&[same], &[state(true)], modes), Ok(Vec::new()));
        let mut other = ask(0, true);
        other.mode = Some((1280, 720, Some(51_000)));
        assert_eq!(
            plan(&[other], &[state(true)], modes),
            Ok(vec![(
                Step::Mode {
                    output: 0,
                    mode: [1280, 720, 50_000]
                },
                Step::Mode {
                    output: 0,
                    mode: [1920, 1080, 60_000]
                }
            )])
        );
        let mut missing = ask(0, true);
        missing.mode = Some((800, 600, None));
        assert!(plan(&[missing], &[state(true)], modes).is_err());
    }

    #[test]
    fn a_host_that_changes_no_display_and_a_display_named_twice_are_refused() {
        assert!(plan(&[ask(0, true)], &[None], modes).is_err());
        assert!(plan(&[ask(3, true)], &[state(true)], modes).is_err());
        assert!(plan(&[ask(0, true), ask(0, true)], &[state(true)], modes).is_err());
        let mut wide = ask(0, true);
        wide.scale = 8.0;
        assert!(plan(&[wide], &[state(true)], modes).is_err());
    }

    #[test]
    fn adaptive_sync_follows_what_the_display_can() {
        let capable = Some(OutputState {
            enabled: true,
            scale: 1.0,
            position: None,
            adaptive_sync: false,
            adaptive_sync_capable: true,
            rotation: QuarterTurn::Normal,
        });
        assert_eq!(
            plan(&[ask(0, true)], &[capable], modes).map(|s| s.len()),
            Ok(1)
        );
        assert_eq!(
            plan(&[ask(0, true)], &[state(true)], modes).map(|s| s.len()),
            Ok(0)
        );
        let mut on = ask(0, true);
        on.adaptive_sync = Some(true);
        assert_eq!(plan(&[on], &[state(true)], modes).map(|s| s.len()), Ok(0));
    }
}
