//! Input for the 3D camera of a canvas in 3D (design: `05g` §15, `02e` §11 "Camera control";
//! DECISIONS.md DS-68).
//!
//! The Stage gathers what the user asks of the camera and the camera's controller — the 3D
//! workstream's, at the start of each frame of a spatial view — takes it
//! ([`Stage::take_camera_input`]): "held keys and pointer movement are added up at the moment the
//! frame is started" (`05g` §15). Nothing is integrated here.
//!
//! - **Held commands.** A key the binding table binds to one of `command::CAMERA_*` (fly forward,
//!   back, left, right, down, up; turn left, right, up, down), pressed while no text field and no
//!   program window has the keyboard (nothing has it, or an element with no field focused: after
//!   `Tab` docks the camera at a card, DS-75) and the output with the pointer shows a canvas in 3D,
//!   holds that command until its key is released — whatever the modifiers at the release.
//!   Keyboard focus taken by an element or a window, the keyboard lost, or the canvas leaving 3D
//!   lets go of every held command.
//! - **Look.** A drag on the background of a canvas in 3D turns the camera (`Grab::Look`): its
//!   motion adds up in device px. A flat canvas pans as before.
//! - **Wheel.** Wheel steps over a canvas in 3D add up, with the touchpad's two-finger scroll and
//!   pinch (a pinch's scale as steps of the flat canvas's zoom), for the controller to dolly or
//!   ignore. Three- and four-finger swipes stay the workspaces' and Overview's.
//!
//! Cost: one comparison per key and per pointer event over a canvas in 3D; nothing per frame
//! unless a controller takes input, and the output keeps composing only while a command is held or
//! a look drag lasts ([`Stage::camera_input_active`]).

use crate::host::Host;
use crate::input::camera::WHEEL_STEP;
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::Keysym;
use std::sync::mpsc;

/// What a canvas in 3D was asked since its camera's controller last took its input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraInput {
    /// The held commands: bit `k` for `command::CAMERA_FORWARD + k` (`command::camera_bit`).
    pub held: u16,
    /// Look: device px a drag on the background moved since the last take (x right, y down).
    pub look: [f32; 2],
    /// Wheel steps since the last take, positive towards the user as `PointerCtl::Wheel` (a zoom
    /// out on a flat canvas); the touchpad's two-finger scroll and pinch add theirs.
    pub wheel: f32,
    /// When the input was last taken, or the first command was pressed after none was held: the
    /// controller integrates from here (`05g` §15 caps the step at 50 ms).
    pub since: Ns,
}

/// The test's (and a driver's) calls of this module (`StageCtl::Camera3d`).
#[derive(Debug)]
#[non_exhaustive]
pub enum Camera3dCtl {
    /// [`Stage::take_camera_input`] at the Stage's now, and [`Stage::camera_input_active`] before
    /// the take.
    Take {
        view: u32,
        reply: mpsc::Sender<(CameraInput, bool)>,
    },
}

/// The seat's input for one canvas in 3D at a time: the one under the pointer when it came.
#[derive(Debug, Default)]
pub(crate) struct Camera3dInput {
    pub view: Option<u32>,
    pub held: u16,
    /// The keys holding each command, by keysym with letters folded to lower case, so that the
    /// release clears it whatever the modifiers then (`Shift` let go first turns `W` into `w`).
    pub keys: Vec<(Keysym, u16)>,
    pub look: [f32; 2],
    pub wheel: f32,
    pub since: Ns,
    /// A look drag is under way (`Grab::Look`).
    pub looking: bool,
}

/// `keysym` with ASCII capitals folded to lower case.
fn fold(keysym: Keysym) -> Keysym {
    if (0x41..=0x5a).contains(&keysym) {
        keysym + 0x20
    } else {
        keysym
    }
}

impl<H: Host> Stage<H> {
    /// The canvas in 3D of the output with the pointer, if it shows one.
    pub(crate) fn pointer_canvas_3d(&self) -> Option<u32> {
        let v = self.canvas_view(self.seat.output)?;
        self.is_spatial(v).then_some(v)
    }

    /// Input for canvas `view` from now on: another canvas's is dropped.
    fn camera_input_for(&mut self, view: u32) -> &mut Camera3dInput {
        let c = &mut self.seat.camera3d;
        if c.view != Some(view) {
            *c = Camera3dInput {
                view: Some(view),
                since: now_ns(),
                ..Camera3dInput::default()
            };
        }
        c
    }

    /// The output showing canvas `view` composes for its controller (a frame in 3D is whole).
    fn camera_wants_frame(&mut self, view: u32) {
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
        {
            self.damage_output(o);
            self.arm_dirty(now_ns());
        }
    }

    /// The release of a key that holds a camera command: the command lets go. Returns whether
    /// the key held one.
    pub(crate) fn camera_key_released(&mut self, keysym: Keysym) -> bool {
        let k = fold(keysym);
        let c = &mut self.seat.camera3d;
        let Some(at) = c.keys.iter().position(|&(s, _)| s == k) else {
            return false;
        };
        let (_, bit) = c.keys.swap_remove(at);
        if !c.keys.iter().any(|&(_, b)| b == bit) {
            c.held &= !bit;
        }
        true
    }

    /// A press of a key bound to the held camera command `bit`, with nothing having the keyboard:
    /// held while the output with the pointer shows a canvas in 3D (a repeat changes nothing).
    /// Returns whether the key was the camera's.
    pub(crate) fn camera_key_pressed(&mut self, keysym: Keysym, bit: u16) -> bool {
        let Some(view) = self.pointer_canvas_3d() else {
            return false;
        };
        let k = fold(keysym);
        let c = self.camera_input_for(view);
        if c.held == 0 {
            c.since = now_ns();
        }
        if !c.keys.contains(&(k, bit)) {
            c.keys.push((k, bit));
        }
        c.held |= bit;
        self.camera_wants_frame(view);
        true
    }

    /// Every held camera command lets go: keyboard focus went to an element or a window, the
    /// keyboard was lost, or the canvas left 3D.
    pub(crate) fn camera_keys_released(&mut self) {
        let c = &mut self.seat.camera3d;
        c.keys.clear();
        c.held = 0;
    }

    /// A look drag on canvas `view` moved `d` device px.
    pub(crate) fn camera_look(&mut self, view: u32, d: [f64; 2]) {
        let c = self.camera_input_for(view);
        c.look[0] += d[0] as f32;
        c.look[1] += d[1] as f32;
        self.camera_wants_frame(view);
    }

    /// A look drag on canvas `view` began or ended.
    pub(crate) fn camera_looking(&mut self, view: u32, on: bool) {
        self.camera_input_for(view).looking = on;
        if on {
            self.camera_wants_frame(view);
        }
    }

    /// Wheel steps over canvas `view` (the wheel, two-finger scroll, a pinch's scale).
    pub(crate) fn camera_wheel(&mut self, view: u32, steps: f32) {
        if steps == 0.0 || !steps.is_finite() {
            return;
        }
        self.camera_input_for(view).wheel += steps;
        self.camera_wants_frame(view);
    }

    /// A pinch's scale going from `from` to `to` (relative to its start), as wheel steps: the flat
    /// canvas's zoom of × 1.2 a step, fingers apart zooming in (negative steps).
    pub(crate) fn camera_pinch(&mut self, view: u32, from: f32, to: f32) {
        if from > 0.0 && to > 0.0 {
            let steps = -((to / from).ln() as f64 / WHEEL_STEP.ln()) as f32;
            self.camera_wheel(view, steps);
        }
    }

    /// Takes canvas `view`'s camera input at `now`, the start of one of its frames (`05g` §15):
    /// the held commands, and the look and wheel since the last take (then cleared), with when
    /// that was. Nothing for a canvas that is not in 3D (it lets go of what it held) or another
    /// than the one the input came to.
    pub fn take_camera_input(&mut self, view: u32, now: Ns) -> CameraInput {
        if !self.is_spatial(view) {
            if self.seat.camera3d.view == Some(view) {
                self.seat.camera3d = Camera3dInput::default();
            }
            return CameraInput {
                since: now,
                ..CameraInput::default()
            };
        }
        let c = &mut self.seat.camera3d;
        if c.view != Some(view) {
            return CameraInput {
                since: now,
                ..CameraInput::default()
            };
        }
        let taken = CameraInput {
            held: c.held,
            look: c.look,
            wheel: c.wheel,
            since: c.since,
        };
        c.look = [0.0; 2];
        c.wheel = 0.0;
        // The frame takes at its present time, ahead of the clock, and `Camera3dCtl::Take` at the
        // clock's now: never step back, or the next take would count that stretch twice.
        c.since = c.since.max(now);
        taken
    }

    /// Whether canvas `view` has camera input held: a command, or a look drag. The output keeps
    /// composing frames for its controller while it does.
    pub fn camera_input_active(&self, view: u32) -> bool {
        let c = &self.seat.camera3d;
        c.view == Some(view) && (c.held != 0 || c.looking) && self.is_spatial(view)
    }

    /// `StageCtl::Camera3d`.
    pub(crate) fn on_camera3d_ctl(&mut self, ctl: Camera3dCtl) {
        match ctl {
            Camera3dCtl::Take { view, reply } => {
                let active = self.camera_input_active(view);
                let _ = reply.send((self.take_camera_input(view, now_ns()), active));
            }
        }
    }
}
