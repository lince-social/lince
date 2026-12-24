use crate::host::Host;
use crate::input::camera::WHEEL_STEP;
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::Keysym;
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraInput {
    pub held: u16,
    pub look: [f32; 2],
    pub wheel: f32,
    pub since: Ns,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Camera3dCtl {
    Take {
        view: u32,
        reply: mpsc::Sender<(CameraInput, bool)>,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Camera3dInput {
    pub view: Option<u32>,
    pub held: u16,
    pub keys: Vec<(Keysym, u16)>,
    pub look: [f32; 2],
    pub wheel: f32,
    pub since: Ns,
    pub looking: bool,
}

fn fold(keysym: Keysym) -> Keysym {
    if (0x41..=0x5a).contains(&keysym) {
        keysym + 0x20
    } else {
        keysym
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn pointer_canvas_3d(&self) -> Option<u32> {
        let v = self.canvas_view(self.seat.output)?;
        self.is_spatial(v).then_some(v)
    }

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

    pub(crate) fn camera_keys_released(&mut self) {
        let c = &mut self.seat.camera3d;
        c.keys.clear();
        c.held = 0;
    }

    pub(crate) fn camera_look(&mut self, view: u32, d: [f64; 2]) {
        let c = self.camera_input_for(view);
        c.look[0] += d[0] as f32;
        c.look[1] += d[1] as f32;
        self.camera_wants_frame(view);
    }

    pub(crate) fn camera_looking(&mut self, view: u32, on: bool) {
        self.camera_input_for(view).looking = on;
        if on {
            self.camera_wants_frame(view);
        }
    }

    pub(crate) fn camera_wheel(&mut self, view: u32, steps: f32) {
        if steps == 0.0 || !steps.is_finite() {
            return;
        }
        self.camera_input_for(view).wheel += steps;
        self.camera_wants_frame(view);
    }

    pub(crate) fn camera_pinch(&mut self, view: u32, from: f32, to: f32) {
        if from > 0.0 && to > 0.0 {
            let steps = -((to / from).ln() as f64 / WHEEL_STEP.ln()) as f32;
            self.camera_wheel(view, steps);
        }
    }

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
        c.since = c.since.max(now);
        taken
    }

    pub fn camera_input_active(&self, view: u32) -> bool {
        let c = &self.seat.camera3d;
        c.view == Some(view) && (c.held != 0 || c.looking) && self.is_spatial(view)
    }

    pub(crate) fn on_camera3d_ctl(&mut self, ctl: Camera3dCtl) {
        match ctl {
            Camera3dCtl::Take { view, reply } => {
                let active = self.camera_input_active(view);
                let _ = reply.send((self.take_camera_input(view, now_ns()), active));
            }
        }
    }
}
