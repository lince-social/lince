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
//! - **A half turn** shows the same picture turned by 180°: the planes' `rotation`, the cursor
//!   plane turned too and put at the mirrored place.
//! - **A quarter turn** (H-30) shows a picture of the other shape, turned by the primary plane:
//!   - **Checked first, with nothing changed:** a buffer of the other shape is made in each
//!     modifier tier in turn, tested on the plane with its `rotation` (a test-only commit) and
//!     freed again. A plane that cannot turn that far, or a driver that takes no such buffer
//!     turned, refuses there.
//!   - **Shown by the path a mode change takes** (H-28): the turn is noted on the slot
//!     ([`Asked::quarter_next`]) and a probe is started; `reconcile` takes it
//!     ([`Slot::adopt_quarter`]) and sets the output again — rings of the other shape, one
//!     blocking mode set on the helper thread whose request names the turn and the picture's
//!     size ([`Asked::enable_entries`]) — and the output is described again with its sides
//!     exchanged when that is done. Upright again goes the same way back.
//!   - **The cursor plane is not turned** (i915's turns by half turns only): its image is
//!     written turned (`Cursor::set_turn`) and put where the turned picture shows it
//!     ([`Asked::cursor`]).
//!   - **A quarter turn and a half turn do not follow each other directly:** each is asked
//!     from an upright picture, so what puts a change back is always a change this file makes.
//! - No plane step while turned: a program's buffer on a plane of its own would not be turned
//!   with the rest. Touch and tablet points are mapped back onto a turned picture
//!   (`input::layout::LayoutOutput::turn`).
//!
//! **This host keeps no timer.** The Stage's arrangement trial is the only caller of off, on
//! and the turn (`Stage::try_arrangement`): it arms the deadline that asks for what was there
//! before, and only then calls here. Scale, place and adaptive sync are also the user's saved
//! choices, given at start by the configuration and here while running.
//!
//! Never run: the owner's real Park session is its first run (`HANDOFF.md`, "Never run").

use super::DrmHost;
use super::slot::{Slot, SlotState};
use crate::config::OutputConfig;
use crate::kms::commit::{AtomicRequest, CommitFlags, CursorPlane, OutputProps};
use crate::scanout::{RingRequest, modifier_tiers};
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

/// A picture turned a quarter turn on its display (H-30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quarter {
    /// [`QuarterTurn::Clockwise90`] or [`QuarterTurn::Clockwise270`]: how the picture shows.
    pub turn: QuarterTurn,
    /// The primary plane's `rotation` property and its value for this turn.
    pub prop: u32,
    pub value: u64,
}

/// The name of the `rotation` value that shows a picture turned by `turn`. The kernel counts a
/// plane's rotation counter-clockwise, so a picture turned 90° clockwise is "rotate-270".
pub fn rotation_name(turn: QuarterTurn) -> Option<&'static str> {
    match turn {
        QuarterTurn::Clockwise90 => Some("rotate-270"),
        QuarterTurn::Clockwise270 => Some("rotate-90"),
        QuarterTurn::Normal | QuarterTurn::UpsideDown => None,
    }
}

/// What an output was asked to show while running. Nothing until asked; then every commit of
/// the output carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// Adaptive sync: the CRTC's `VRR_ENABLED` and its value.
    pub sync: Option<(u32, bool)>,
    pub turn: Option<Turn>,
    /// The quarter turn the output shows (H-30): its rings and its description have the other
    /// shape. Never together with a half turn.
    pub quarter: Option<Quarter>,
    /// A quarter turn asked for (`Some(None)`: upright again) that the next probe's
    /// `reconcile` takes: the mode set that shows it has not been started yet.
    pub quarter_next: Option<Option<Quarter>>,
}

impl Asked {
    /// The picture shows turned half a turn.
    pub fn half_turn(&self) -> bool {
        self.turn.is_some_and(|t| t.half)
    }

    /// The picture shows turned, by half a turn or a quarter turn.
    pub fn turned(&self) -> bool {
        self.half_turn() || self.quarter.is_some()
    }

    /// How the picture shows now.
    pub fn shown(&self) -> QuarterTurn {
        match self.quarter {
            Some(q) => q.turn,
            None if self.half_turn() => QuarterTurn::UpsideDown,
            None => QuarterTurn::Normal,
        }
    }

    /// How the picture shows once what was asked for is done: what a change is compared with,
    /// and what the Stage is told the output shows.
    pub fn wanted(&self) -> QuarterTurn {
        match self.quarter_next {
            Some(Some(q)) => q.turn,
            Some(None) if self.half_turn() => QuarterTurn::UpsideDown,
            Some(None) => QuarterTurn::Normal,
            None => self.shown(),
        }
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
        if let Some(q) = self.quarter {
            req.set(props.primary.id, q.prop, q.value);
        }
    }

    /// What the request that sets the output again carries for a quarter turn (H-30), after
    /// `AtomicRequest::enable_output` wrote the upright state: the whole picture (`picture`
    /// px, the ring's size) as the plane's source, turned onto the mode's rectangle.
    pub fn enable_entries(
        &self,
        props: &OutputProps,
        picture: (u32, u32),
        req: &mut AtomicRequest,
    ) {
        if let Some(q) = self.quarter {
            req.plane_source(&props.primary, [0, 0, picture.0, picture.1]);
            req.set(props.primary.id, q.prop, q.value);
        }
    }

    /// Where the cursor plane goes on a display of `size` px, given where it would go on an
    /// upright picture. Half a turn: the mirrored place (the plane turns its buffer about its
    /// own middle). A quarter turn: where the turned picture shows the image's corner — the
    /// plane is not turned and `image` (the upright image's width and height) was written into
    /// its buffer already turned (`Cursor::set_turn`).
    pub fn cursor(&self, plane: CursorPlane, size: (u32, u32), image: [u32; 2]) -> CursorPlane {
        let inside = |v: i64| v.clamp(-1_073_741_824, 1_073_741_824) as i32;
        match (plane, self.quarter) {
            (
                CursorPlane::Show {
                    fb,
                    pos,
                    size: side,
                },
                Some(q),
            ) => {
                let (x, y) = (i64::from(pos[0]), i64::from(pos[1]));
                let pos = match q.turn {
                    QuarterTurn::Clockwise90 => [
                        inside(i64::from(size.0) - y - i64::from(image[1])),
                        inside(x),
                    ],
                    _ => [
                        inside(y),
                        inside(i64::from(size.1) - x - i64::from(image[0])),
                    ],
                };
                CursorPlane::Show {
                    fb,
                    pos,
                    size: side,
                }
            }
            (
                CursorPlane::Show {
                    fb,
                    pos,
                    size: side,
                },
                None,
            ) if self.half_turn() => {
                let far = |display: u32, at: i32, side: u32| {
                    inside(i64::from(display) - i64::from(at) - i64::from(side))
                };
                CursorPlane::Show {
                    fb,
                    pos: [far(size.0, pos[0], side[0]), far(size.1, pos[1], side[1])],
                    size: side,
                }
            }
            (other, _) => other,
        }
    }
}

impl Slot {
    /// Takes the quarter turn asked for (H-30), in `reconcile`. Whether the picture's shape
    /// changes: the caller then sets the output again, which makes rings of that shape. The
    /// cursor's image is written turned for the new picture here; the mode set's request hides
    /// the cursor plane and the next commit shows it in its place.
    pub(super) fn adopt_quarter(&mut self) -> bool {
        let Some(next) = self.asked.quarter_next.take() else {
            return false;
        };
        if next == self.asked.quarter {
            return false;
        }
        self.asked.quarter = next;
        self.cursor
            .set_turn(next.map_or(QuarterTurn::Normal, |q| q.turn));
        true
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
        let capable = slot.props.crtc_vrr_enabled.is_some()
            && self
                .snapshot
                .connector(slot.connector)
                .is_some_and(|c| c.vrr_capable());
        Some(OutputState {
            enabled: slot.state != SlotState::Off,
            scale: slot.scale,
            position: slot.position,
            adaptive_sync: slot.vrr,
            adaptive_sync_capable: capable,
            rotation: slot.asked.wanted(),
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
        if on
            && !self
                .snapshot
                .connector(slot.connector)
                .is_some_and(|c| c.vrr_capable())
        {
            return Err(format!("{name} cannot do adaptive sync."));
        }
        let mut req = AtomicRequest::new();
        req.set(slot.props.crtc, prop, u64::from(on));
        if let Err(e) = self.dev.commit(
            &req,
            CommitFlags {
                test_only: true,
                ..CommitFlags::default()
            },
        ) {
            return Err(format!(
                "{name} does not change adaptive sync while it shows a picture ({e}): the saved choice is taken at the next start."
            ));
        }
        self.configured(name).vrr = Some(on);
        let slot = &mut self.slots[o];
        slot.vrr = on;
        slot.asked.sync = Some((prop, on));
        self.described_again();
        Ok(())
    }

    /// The picture turned, or upright again. Half a turn is a property of the planes; a quarter
    /// turn is a picture of the other shape (H-30). The two are asked from an upright picture
    /// only, so every change made here can be put back by a change made here.
    fn change_turn(&mut self, o: OutputId, name: &str, turn: QuarterTurn) -> Result<(), String> {
        let slot = &self.slots[o];
        if slot.state == SlotState::Off {
            if self.cfg.output(name).enabled {
                self.start_probe(false);
            }
            return Ok(());
        }
        if slot.asked.wanted() == turn {
            return Ok(());
        }
        if slot.asked.quarter_next.is_some() && slot.asked.shown() == turn {
            self.slots[o].asked.quarter_next = None;
            return Ok(());
        }
        if matches!(slot.state, SlotState::Modesetting { .. }) || slot.asked.quarter_next.is_some()
        {
            return Err(format!(
                "{name} is changing its mode: try again in a moment."
            ));
        }
        if slot.state != SlotState::Active {
            return Err(format!("{name} shows nothing now: try again when it does."));
        }
        let shown = slot.asked.shown();
        match turn {
            QuarterTurn::Clockwise90 | QuarterTurn::Clockwise270
                if shown == QuarterTurn::UpsideDown =>
            {
                Err(format!(
                    "{name} shows its picture upside down: preview it upright and keep that, then turn it a quarter turn."
                ))
            }
            QuarterTurn::Clockwise90 | QuarterTurn::Clockwise270 => {
                self.change_quarter(o, name, turn)
            }
            QuarterTurn::UpsideDown if shown.swaps_axes() => Err(format!(
                "{name} shows its picture turned a quarter turn: preview it upright and keep that, then turn it upside down."
            )),
            QuarterTurn::Normal if shown.swaps_axes() => {
                self.slots[o].asked.quarter_next = Some(None);
                self.start_probe(false);
                Ok(())
            }
            QuarterTurn::Normal | QuarterTurn::UpsideDown => {
                self.change_half(o, name, turn == QuarterTurn::UpsideDown)
            }
        }
    }

    /// A quarter turn (H-30), from an upright picture or from the other quarter turn: once the
    /// kernel accepted a buffer of the other shape turned on the plane ([`Self::test_quarter`]),
    /// the turn is left to the next probe's `reconcile`, which sets the output again.
    fn change_quarter(&mut self, o: OutputId, name: &str, turn: QuarterTurn) -> Result<(), String> {
        let slot = &self.slots[o];
        let quarter = rotation_name(turn).and_then(|value| {
            let props = &self.snapshot.plane(slot.asg.primary)?.props;
            Some(Quarter {
                turn,
                prop: props.id("rotation")?,
                value: props.enum_value("rotation", value)?,
            })
        });
        let Some(quarter) = quarter else {
            return Err(format!(
                "{name}'s display plane cannot turn its picture a quarter turn."
            ));
        };
        self.test_quarter(o, name, quarter)?;
        self.slots[o].asked.quarter_next = Some(Some(quarter));
        self.start_probe(false);
        Ok(())
    }

    /// Whether the kernel takes output `o`'s primary plane showing a buffer of the other shape
    /// turned by `quarter`: in each modifier tier in turn (H-07's, as for a mode set), one
    /// buffer is made, tested on the plane over the whole mode (a test-only commit that may
    /// ask for a mode set, as the commit that shows it does) and freed. **Nothing is committed
    /// and nothing is kept**: every buffer made here is freed before this returns, and no
    /// frame ever rendered into one.
    fn test_quarter(&mut self, o: OutputId, name: &str, quarter: Quarter) -> Result<(), String> {
        let slot = &self.slots[o];
        let fourcc = self.cfg.format;
        let (w, h) = slot.size();
        let (plane, crtc) = (slot.props.primary.clone(), slot.props.crtc);
        let (Some(primary), Ok(wide), Ok(high)) = (
            self.snapshot.plane(slot.asg.primary),
            i32::try_from(w),
            i32::try_from(h),
        ) else {
            return Err(format!(
                "{name}'s display plane cannot turn its picture a quarter turn."
            ));
        };
        let supported = self.alloc.modifiers(fourcc, &primary.modifiers_for(fourcc));
        let mut why = String::from("the plane and the allocator share no buffer layout");
        for modifiers in modifier_tiers(&supported) {
            let ring = RingRequest {
                width: h,
                height: w,
                fourcc,
                modifiers,
                count: 1,
            };
            let bufs = match self.alloc.allocate(self.dev.as_ref(), &ring) {
                Ok(bufs) => bufs,
                Err(e) => {
                    why = e.to_string();
                    continue;
                }
            };
            let tested = match bufs.first() {
                Some(buf) => {
                    let mut req = AtomicRequest::new();
                    req.plane_rect(&plane, crtc, buf.fb, [0, 0, h, w], [0, 0, wide, high]);
                    req.set(plane.id, quarter.prop, quarter.value);
                    self.dev
                        .commit(&req, CommitFlags::TEST_MODESET)
                        .map_err(|e| e.to_string())
                }
                None => Err("no buffer was made".to_string()),
            };
            for buf in bufs {
                self.alloc.release(self.dev.as_ref(), buf);
            }
            match tested {
                Ok(()) => return Ok(()),
                Err(e) => why = e,
            }
        }
        Err(format!(
            "{name} cannot show its picture turned a quarter turn ({why})."
        ))
    }

    /// The picture turned half a turn or upright again, once the kernel accepted the planes'
    /// rotation without a mode set.
    fn change_half(&mut self, o: OutputId, name: &str, half: bool) -> Result<(), String> {
        let slot = &self.slots[o];
        if slot.asked.half_turn() == half {
            return Ok(());
        }
        let turn_prop = |plane: u32| -> Option<TurnProp> {
            let props = &self.snapshot.plane(plane)?.props;
            Some((
                props.id("rotation")?,
                props.enum_value("rotation", "rotate-0")?,
                props.enum_value("rotation", "rotate-180")?,
            ))
        };
        let Some(primary) = turn_prop(slot.asg.primary) else {
            return Err(format!("{name}'s display plane cannot turn its picture."));
        };
        let cursor = match (&slot.props.cursor, slot.asg.cursor) {
            (Some(_), Some(plane)) => match turn_prop(plane) {
                Some(prop) => Some(prop),
                None => {
                    return Err(format!(
                        "{name}'s cursor plane cannot be turned with the picture."
                    ));
                }
            },
            _ => None,
        };
        let asked = Asked {
            turn: Some(Turn {
                half,
                primary,
                cursor,
            }),
            ..slot.asked
        };
        let mut req = AtomicRequest::new();
        Asked {
            sync: None,
            ..asked
        }
        .entries(&slot.props, &mut req);
        if let Err(e) = self.dev.commit(
            &req,
            CommitFlags {
                test_only: true,
                ..CommitFlags::default()
            },
        ) {
            return Err(format!("{name} cannot show its picture turned ({e})."));
        }
        let slot = &mut self.slots[o];
        slot.asked = asked;
        slot.cursor.forget();
        self.rebuild_layout();
        self.queue(HostEvent::OutputChanged { output: o });
        Ok(())
    }

    /// The display turned off or on: the configuration's entry changes and a probe is started,
    /// whose `reconcile` detaches the connector or brings it back.
    fn change_enabled(&mut self, o: OutputId, name: &str, on: bool) -> Result<(), String> {
        let slot = &self.slots[o];
        if matches!(slot.state, SlotState::Modesetting { .. }) {
            return Err(format!(
                "{name} is changing its mode: try again in a moment."
            ));
        }
        if (slot.state != SlotState::Off) == on && self.cfg.output(name).enabled == on {
            return Ok(());
        }
        if !on
            && !self
                .wanted_connectors()
                .iter()
                .any(|c| *c != slot.connector)
        {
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
        let turned = Asked {
            turn: Some(Turn {
                half: true,
                primary: (22, 1, 4),
                cursor: Some((52, 1, 4)),
            }),
            ..Asked::default()
        };
        let plane = CursorPlane::Show {
            fb: 7,
            pos: [100, 200],
            size: [64, 64],
        };
        let image = [12, 19];
        assert_eq!(upright.cursor(plane, (1920, 1080), image), plane);
        assert_eq!(
            turned.cursor(plane, (1920, 1080), image),
            CursorPlane::Show {
                fb: 7,
                pos: [1920 - 100 - 64, 1080 - 200 - 64],
                size: [64, 64]
            }
        );
        let edge = CursorPlane::Show {
            fb: 7,
            pos: [-4, 0],
            size: [64, 64],
        };
        assert_eq!(
            turned.cursor(edge, (1920, 1080), image),
            CursorPlane::Show {
                fb: 7,
                pos: [1920 + 4 - 64, 1080 - 64],
                size: [64, 64]
            }
        );
        assert_eq!(
            turned.cursor(CursorPlane::Hide, (1920, 1080), image),
            CursorPlane::Hide
        );
        let back = Asked {
            turn: Some(Turn {
                half: false,
                primary: (22, 1, 4),
                cursor: None,
            }),
            ..Asked::default()
        };
        assert_eq!(back.cursor(plane, (1920, 1080), image), plane);
        assert_eq!(
            (turned.shown(), turned.wanted(), back.shown()),
            (
                QuarterTurn::UpsideDown,
                QuarterTurn::UpsideDown,
                QuarterTurn::Normal
            )
        );
    }

    fn quarter(turn: QuarterTurn) -> Quarter {
        Quarter {
            turn,
            prop: 22,
            value: if turn == QuarterTurn::Clockwise90 {
                8
            } else {
                2
            },
        }
    }

    #[test]
    fn a_quarter_turned_display_puts_the_cursors_turned_image_where_the_picture_shows_it() {
        let plane = CursorPlane::Show {
            fb: 7,
            pos: [100, 200],
            size: [64, 64],
        };
        let image = [12u32, 19];
        for turn in [QuarterTurn::Clockwise90, QuarterTurn::Clockwise270] {
            let asked = Asked {
                quarter: Some(quarter(turn)),
                ..Asked::default()
            };
            let CursorPlane::Show { pos, size, .. } = asked.cursor(plane, (1920, 1080), image)
            else {
                panic!("shown")
            };
            assert_eq!(size, [64, 64], "the plane's buffer keeps its size");
            for (ix, iy) in [(0u32, 0u32), (11, 0), (0, 18), (11, 18), (4, 7)] {
                let picture = [f64::from(100 + ix) + 0.5, f64::from(200 + iy) + 0.5];
                let shows = turn.point(picture, [1080, 1920]).expect("a point");
                let in_image = turn
                    .point([f64::from(ix) + 0.5, f64::from(iy) + 0.5], image)
                    .expect("a point");
                assert_eq!(
                    [
                        f64::from(pos[0]) + in_image[0],
                        f64::from(pos[1]) + in_image[1]
                    ],
                    shows,
                    "{turn:?} pixel {ix},{iy}"
                );
            }
        }
        let asked = Asked {
            quarter: Some(quarter(QuarterTurn::Clockwise90)),
            ..Asked::default()
        };
        assert_eq!(
            asked.cursor(CursorPlane::Hide, (1920, 1080), image),
            CursorPlane::Hide
        );
        assert_eq!(
            (asked.shown(), asked.wanted()),
            (QuarterTurn::Clockwise90, QuarterTurn::Clockwise90)
        );
        let leaving = Asked {
            quarter_next: Some(None),
            ..asked
        };
        assert_eq!(
            (leaving.shown(), leaving.wanted()),
            (QuarterTurn::Clockwise90, QuarterTurn::Normal)
        );
    }

    #[test]
    fn a_quarter_turn_names_the_planes_rotation_and_the_pictures_size() {
        assert_eq!(rotation_name(QuarterTurn::Clockwise90), Some("rotate-270"));
        assert_eq!(rotation_name(QuarterTurn::Clockwise270), Some("rotate-90"));
        assert_eq!(rotation_name(QuarterTurn::UpsideDown), None);
        let asked = Asked {
            turn: Some(Turn {
                half: false,
                primary: (22, 1, 4),
                cursor: None,
            }),
            quarter: Some(quarter(QuarterTurn::Clockwise90)),
            ..Asked::default()
        };
        let props = crate::kms::commit::tests::output_props();
        let mut req = AtomicRequest::new();
        asked.entries(&props, &mut req);
        assert_eq!(req.get(props.primary.id, 22), Some(8));
        let mut req = AtomicRequest::new();
        asked.enable_entries(&props, (1080, 1920), &mut req);
        assert_eq!(
            req.get(props.primary.id, props.primary.src[2]),
            Some(1080 << 16)
        );
        assert_eq!(
            req.get(props.primary.id, props.primary.src[3]),
            Some(1920 << 16)
        );
        assert_eq!(req.get(props.primary.id, 22), Some(8));
        let mut req = AtomicRequest::new();
        Asked::default().enable_entries(&props, (1920, 1080), &mut req);
        assert!(req.is_empty());
    }
}
