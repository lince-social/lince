//! A display changed while the host runs (H-29; the Stage's DS-133): turned off or on, its
//! scale, its place among the displays, adaptive sync, its picture turned half a turn.
//!
//! - **Off and on set no mode here.** The configuration's entry for the connector is changed
//!   and a probe is started; `reconcile` then does what it always did for a connector turned off
//!   by configuration (one commit that detaches it, the slot kept for the Stage's output index)
//!   or for a connector that appears (rings, one blocking mode set on the helper thread). **The
//!   last display that is on is never turned off**: another connected connector must stay
//!   enabled.
//! - **Scale and place commit nothing.** The slot's value changes, the outputs are described
//!   and laid out again, and the Stage hears `OutputChanged`.
//! - **Adaptive sync and a half turn are taken only after the kernel checked them**: a test-only
//!   commit of the CRTC's `VRR_ENABLED`, or of the planes' `rotation`, without a mode set. A
//!   driver that needs a mode set for it, or cannot do it, refuses there and nothing was
//!   committed. Once taken, every commit of the output carries the properties ([`Asked`]), as a
//!   magnified output's commits carry its part (H-27).
//! - **A half turn only.** The plane shows the same picture turned by 180° and the cursor plane
//!   is turned and put at the mirrored place. A quarter turn needs a picture of the other shape
//!   (rings of the swapped size, the description's sides swapped) and a cursor image turned in
//!   software: not done. No plane step while turned: a program's buffer on a plane of its own
//!   would not be turned with the rest. Touch and tablet points on a turned display are not
//!   mapped back (`magnify::QuarterTurn::point` is the arithmetic).
//!
//! **This host keeps no timer.** The Stage's arrangement trial is the only caller of off, on
//! and the turn (`Stage::try_arrangement`): it arms the deadline that asks for what was there
//! before, and only then calls here. Scale, place and adaptive sync are also the user's saved
//! choices, given at start by the configuration and here while running.
//!
//! Never run: the owner's check on a TTY is its first run (`HANDOFF.md`, "Never run").

use super::DrmHost;
use super::slot::SlotState;
use crate::config::OutputConfig;
use crate::kms::commit::{AtomicRequest, CommitFlags, CursorPlane, OutputProps};
use lince_stage::host::magnify::QuarterTurn;
use lince_stage::host::{HostEvent, OutputChange, OutputId, OutputState};
use lince_stage::time::now_ns;

/// A plane's `rotation` property with the values of "rotate-0" and "rotate-180".
pub type TurnProp = (u32, u64, u64);

/// A picture turned on its display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    /// Turned half a turn; false: upright again.
    pub half: bool,
    pub primary: TurnProp,
    /// The cursor plane's, when the output has a cursor plane.
    pub cursor: Option<TurnProp>,
}

/// What an output was asked to show while running. Nothing until asked; then every commit of
/// the output carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// Adaptive sync: the CRTC's `VRR_ENABLED` and its value.
    pub sync: Option<(u32, bool)>,
    pub turn: Option<Turn>,
}

impl Asked {
    /// The picture shows turned half a turn.
    pub fn half_turn(&self) -> bool {
        self.turn.is_some_and(|t| t.half)
    }

    /// The properties a commit of the output carries.
    pub fn entries(&self, props: &OutputProps, req: &mut AtomicRequest) {
        if let Some((prop, on)) = self.sync {
            req.set(props.crtc, prop, u64::from(on));
        }
        if let Some(turn) = self.turn {
            let value = |(_, upright, half): TurnProp| if turn.half { half } else { upright };
            req.set(props.primary.id, turn.primary.0, value(turn.primary));
            if let (Some(cursor), Some(plane)) = (turn.cursor, &props.cursor) {
                req.set(plane.id, cursor.0, value(cursor));
            }
        }
    }

    /// Where the cursor plane goes on a display of `size` px: on a turned one, the mirrored
    /// place (the plane turns its image about its own middle).
    pub fn cursor(&self, plane: CursorPlane, size: (u32, u32)) -> CursorPlane {
        match plane {
            CursorPlane::Show { fb, pos, size: image } if self.half_turn() => {
                let far = |side: u32, at: i32, image: u32| (i64::from(side) - i64::from(at) - i64::from(image)).clamp(-1_073_741_824, 1_073_741_824) as i32;
                CursorPlane::Show { fb, pos: [far(size.0, pos[0], image[0]), far(size.1, pos[1], image[1])], size: image }
            }
            other => other,
        }
    }
}

impl DrmHost {
    /// The configuration's entry for the connector named `name`, made when it has none.
    fn configured(&mut self, name: &str) -> &mut OutputConfig {
        let at = match self.cfg.outputs.iter().position(|c| c.name == name) {
            Some(at) => at,
            None => {
                self.cfg.outputs.push(OutputConfig::named(name));
                self.cfg.outputs.len() - 1
            }
        };
        &mut self.cfg.outputs[at]
    }

    /// The outputs described and laid out again after a slot's scale or adaptive sync changed:
    /// the Stage hears of every description that differs.
    fn described_again(&mut self) {
        for output in self.rebuild_descs() {
            self.queue(HostEvent::OutputChanged { output });
        }
        self.rebuild_layout();
        self.update_cursors(now_ns());
    }

    /// What output `o` shows beyond its description.
    pub(super) fn state_of(&self, o: OutputId) -> Option<OutputState> {
        let slot = self.slots.get(o)?;
        let capable = slot.props.crtc_vrr_enabled.is_some() && self.snapshot.connector(slot.connector).is_some_and(|c| c.vrr_capable());
        Some(OutputState {
            enabled: slot.state != SlotState::Off,
            scale: slot.scale,
            position: slot.position,
            adaptive_sync: slot.vrr,
            adaptive_sync_capable: capable,
            rotation: if slot.asked.half_turn() { QuarterTurn::UpsideDown } else { QuarterTurn::Normal },
        })
    }

    /// Changes one thing about output `o`. `Err` says why not; nothing changed.
    pub(super) fn change(&mut self, o: OutputId, change: OutputChange) -> Result<(), String> {
        if !self.active {
            return Err("The displays belong to another virtual terminal now.".into());
        }
        let Some(slot) = self.slots.get(o) else {
            return Err("This display is not connected.".into());
        };
        let name = slot.name.clone();
        match change {
            OutputChange::Scale(scale) => {
                if !(scale.is_finite() && (0.5..=4.0).contains(&scale)) {
                    return Err("A display's scale is a number from 0.5 to 4.".into());
                }
                self.configured(&name).scale = Some(scale);
                if self.slots[o].scale != scale {
                    self.slots[o].scale = scale;
                    self.described_again();
                }
                Ok(())
            }
            OutputChange::Position(position) => {
                self.configured(&name).position = position;
                if self.slots[o].position != position {
                    self.slots[o].position = position;
                    self.rebuild_layout();
                    self.update_cursors(now_ns());
                }
                Ok(())
            }
            OutputChange::AdaptiveSync(on) => self.change_sync(o, &name, on),
            OutputChange::Rotation(turn) => self.change_turn(o, &name, turn),
            OutputChange::Enabled(on) => self.change_enabled(o, &name, on),
        }
    }

    /// Adaptive sync on or off, once the kernel accepted it without a mode set.
    fn change_sync(&mut self, o: OutputId, name: &str, on: bool) -> Result<(), String> {
        let slot = &self.slots[o];
        if slot.vrr == on {
            self.configured(name).vrr = Some(on);
            return Ok(());
        }
        if slot.state != SlotState::Active {
            return Err(format!("{name} shows nothing now: try again when it does."));
        }
        let Some(prop) = slot.props.crtc_vrr_enabled else {
            return Err(format!("{name}'s display controller has no adaptive sync."));
        };
        if on && !self.snapshot.connector(slot.connector).is_some_and(|c| c.vrr_capable()) {
            return Err(format!("{name} cannot do adaptive sync."));
        }
        let mut req = AtomicRequest::new();
        req.set(slot.props.crtc, prop, u64::from(on));
        if let Err(e) = self.dev.commit(&req, CommitFlags { test_only: true, ..CommitFlags::default() }) {
            return Err(format!("{name} does not change adaptive sync while it shows a picture ({e}): the saved choice is taken at the next start."));
        }
        self.configured(name).vrr = Some(on);
        let slot = &mut self.slots[o];
        slot.vrr = on;
        slot.asked.sync = Some((prop, on));
        // The description says whether a frame shows as soon as it is ready; the Stage redraws
        // the output, and that frame's commit carries the property.
        self.described_again();
        Ok(())
    }

    /// The picture turned half a turn or upright again, once the kernel accepted the planes'
    /// rotation without a mode set.
    fn change_turn(&mut self, o: OutputId, name: &str, turn: QuarterTurn) -> Result<(), String> {
        let half = match turn {
            QuarterTurn::Normal => false,
            QuarterTurn::UpsideDown => true,
            QuarterTurn::Clockwise90 | QuarterTurn::Clockwise270 => return Err("A picture is turned by half a turn only: quarter turns are not available yet.".into()),
        };
        let slot = &self.slots[o];
        if slot.asked.half_turn() == half {
            return Ok(());
        }
        if slot.state != SlotState::Active {
            return Err(format!("{name} shows nothing now: try again when it does."));
        }
        let turn_prop = |plane: u32| -> Option<TurnProp> {
            let props = &self.snapshot.plane(plane)?.props;
            Some((props.id("rotation")?, props.enum_value("rotation", "rotate-0")?, props.enum_value("rotation", "rotate-180")?))
        };
        let Some(primary) = turn_prop(slot.asg.primary) else {
            return Err(format!("{name}'s display plane cannot turn its picture."));
        };
        // A cursor plane that could not turn with the picture would show the pointer upside
        // down and away from what it clicks.
        let cursor = match (&slot.props.cursor, slot.asg.cursor) {
            (Some(_), Some(plane)) => match turn_prop(plane) {
                Some(prop) => Some(prop),
                None => return Err(format!("{name}'s cursor plane cannot be turned with the picture.")),
            },
            _ => None,
        };
        let asked = Asked { turn: Some(Turn { half, primary, cursor }), ..slot.asked };
        let mut req = AtomicRequest::new();
        Asked { sync: None, ..asked }.entries(&slot.props, &mut req);
        if let Err(e) = self.dev.commit(&req, CommitFlags { test_only: true, ..CommitFlags::default() }) {
            return Err(format!("{name} cannot show its picture turned ({e})."));
        }
        let slot = &mut self.slots[o];
        slot.asked = asked;
        // The next commit carries the turn and the cursor's mirrored place; no program buffer
        // stays on a plane of its own.
        slot.cursor.forget();
        self.queue(HostEvent::OutputChanged { output: o });
        Ok(())
    }

    /// The display turned off or on: the configuration's entry changes and a probe is started,
    /// whose `reconcile` detaches the connector or brings it back.
    fn change_enabled(&mut self, o: OutputId, name: &str, on: bool) -> Result<(), String> {
        let slot = &self.slots[o];
        if matches!(slot.state, SlotState::Modesetting { .. }) {
            return Err(format!("{name} is changing its mode: try again in a moment."));
        }
        if (slot.state != SlotState::Off) == on && self.cfg.output(name).enabled == on {
            return Ok(());
        }
        // Never the last display: another connected connector stays enabled by configuration.
        if !on && !self.wanted_connectors().iter().any(|c| *c != slot.connector) {
            return Err("The last display that is on cannot be turned off.".into());
        }
        self.configured(name).enabled = on;
        self.start_probe(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_display_puts_the_cursor_plane_at_the_mirrored_place() {
        let upright = Asked::default();
        let turned = Asked { sync: None, turn: Some(Turn { half: true, primary: (22, 1, 4), cursor: Some((52, 1, 4)) }) };
        let plane = CursorPlane::Show { fb: 7, pos: [100, 200], size: [64, 64] };
        assert_eq!(upright.cursor(plane, (1920, 1080)), plane);
        assert_eq!(turned.cursor(plane, (1920, 1080)), CursorPlane::Show { fb: 7, pos: [1920 - 100 - 64, 1080 - 200 - 64], size: [64, 64] });
        // Partly off the left edge, it is partly off the right one.
        let edge = CursorPlane::Show { fb: 7, pos: [-4, 0], size: [64, 64] };
        assert_eq!(turned.cursor(edge, (1920, 1080)), CursorPlane::Show { fb: 7, pos: [1920 + 4 - 64, 1080 - 64], size: [64, 64] });
        assert_eq!(turned.cursor(CursorPlane::Hide, (1920, 1080)), CursorPlane::Hide);
        // Upright again after a turn: where it was.
        let back = Asked { sync: None, turn: Some(Turn { half: false, primary: (22, 1, 4), cursor: None }) };
        assert_eq!(back.cursor(plane, (1920, 1080)), plane);
    }
}
