use crate::host::Host;
use crate::input::camera::WHEEL_STEP;
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::{Keysym, screen::command};

const TAP_INTERVAL: Ns = 300_000_000;

#[derive(Default, Debug)]
struct Taps {
    previous: [Option<Ns>; 2],
}

impl Taps {
    fn press(&mut self, action: usize, now: Ns) -> bool {
        let tap = &mut self.previous[action];
        if tap
            .take()
            .is_some_and(|t| now >= t && now - t <= TAP_INTERVAL)
        {
            return true;
        }
        *tap = Some(now);
        false
    }
}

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
    taps: Taps,
    approach: Option<(Ns, [f64; 2])>,
    pub sprint: bool,
    tempo: Option<(u32, Ns)>,
    pub jump: bool,
}

impl Camera3dInput {
    pub(crate) fn pace(&mut self, now: Ns, mods: u32) -> f64 {
        use lince_wire::Mods;
        let key = mods & (Mods::SHIFT | Mods::CTRL);
        let factor: f64 = match key {
            Mods::SHIFT => 1.2,
            Mods::CTRL => 0.8,
            _ => {
                self.tempo = None;
                return 1.;
            }
        };
        let (_, at) = self
            .tempo
            .filter(|(held, _)| *held == key)
            .unwrap_or((key, now));
        if now < at {
            return 1.;
        }
        let ticks = 1 + (now - at) / TAP_INTERVAL;
        self.tempo = Some((key, at.saturating_add(ticks * TAP_INTERVAL)));
        factor.powi(ticks.min(16) as i32)
    }
}

fn fold(keysym: Keysym) -> Keysym {
    if (0x41..=0x5a).contains(&keysym) {
        keysym + 0x20
    } else {
        keysym
    }
}

impl<H: Host> Stage<H> {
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
            if Some(bit) == command::camera_bit(command::CAMERA_FORWARD) {
                c.sprint = false;
            }
        }
        true
    }

    pub(crate) fn approach_click(&mut self, view: u32, pos: [f64; 2]) {
        let v = &self.shell().views[view as usize];
        let workspace = v.workspace;
        if !self.has_workspace_surface(workspace) {
            return;
        }
        let r = v.target;
        let now = now_ns();
        let c = self.camera_input_for(view);
        if let Some((last, at)) = c.approach.take()
            && now.saturating_sub(last) <= TAP_INTERVAL
            && (at[0] - pos[0]).hypot(at[1] - pos[1]) <= 6.
        {
            let target = [
                ((pos[0] - f64::from(r.x0)) / f64::from(r.width().max(1))) as f32,
                ((pos[1] - f64::from(r.y0)) / f64::from(r.height().max(1))) as f32,
            ];
            self.send_ui(lince_wire::UiEvent::SurfaceAim {
                workspace,
                target: Some(target),
            });
        } else {
            c.approach = Some((now, pos));
        }
    }

    pub(crate) fn camera_key_pressed(
        &mut self,
        keysym: Keysym,
        bit: u16,
        time: Ns,
        repeat: bool,
    ) -> bool {
        if self.seat.ime.is_some() {
            self.camera_keys_released();
            return false;
        }
        let Some(view) = self
            .canvas_view(self.active_output())
            .filter(|&v| self.is_spatial(v))
        else {
            return false;
        };
        let k = fold(keysym);
        let c = self.camera_input_for(view);
        if c.held == 0 {
            c.since = now_ns();
        }
        if repeat || c.keys.iter().any(|&(key, _)| key == k) {
            return true;
        }
        let first = c.held & bit == 0;
        c.keys.push((k, bit));
        c.held |= bit;
        if first && Some(bit) == command::camera_bit(command::CAMERA_FORWARD) {
            c.sprint = c.taps.press(0, time);
        }
        if first && Some(bit) == command::camera_bit(command::CAMERA_JUMP) {
            if c.taps.press(1, time) {
                c.jump = false;
                self.toggle_flight(view);
                let input = self.camera_input_for(view);
                if input.keys.iter().all(|&(key, _)| key != k) {
                    input.keys.push((k, bit));
                    input.held |= bit;
                    input.since = now_ns();
                }
            } else {
                c.jump = true;
            }
        }
        if first
            && Some(bit) == command::camera_bit(command::CAMERA_USE)
            && !self.return_door(view, None)
        {
            let workspace = self.shell().views[view as usize].workspace;
            self.send_ui(lince_wire::UiEvent::SurfaceAim {
                workspace,
                target: None,
            });
        }
        self.camera_wants_frame(view);
        true
    }

    pub(crate) fn camera_keys_released(&mut self) {
        if let Some(view) = self.seat.camera3d.view
            && let Some(sv) = self.spatial.view_mut(view)
        {
            sv.ctl.drive = Default::default();
        }
        let c = &mut self.seat.camera3d;
        c.keys.clear();
        c.held = 0;
        c.sprint = false;
        c.tempo = None;
        c.jump = false;
        c.taps = Taps::default();
        c.approach = None;
    }

    pub(crate) fn camera_look(&mut self, view: u32, d: [f64; 2]) {
        let c = self.camera_input_for(view);
        if d[0].hypot(d[1]) > 2.0 {
            c.approach = None;
        }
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

#[cfg(test)]
mod tap_tests {
    use super::*;

    #[test]
    fn pace_repeats_by_elapsed_time_and_resets_on_release() {
        use lince_wire::Mods;
        let mut input = Camera3dInput::default();
        assert_eq!(input.pace(0, Mods::SHIFT), 1.2);
        assert_eq!(input.pace(TAP_INTERVAL - 1, Mods::SHIFT), 1.);
        assert_eq!(input.pace(2 * TAP_INTERVAL, Mods::SHIFT), 1.2 * 1.2);
        assert_eq!(input.pace(2 * TAP_INTERVAL, Mods::CTRL), 0.8);
        assert_eq!(input.pace(2 * TAP_INTERVAL, 0), 1.);
        assert_eq!(input.pace(2 * TAP_INTERVAL + 1, Mods::CTRL), 0.8);
        assert_eq!(
            input.pace(2 * TAP_INTERVAL + 2, Mods::CTRL | Mods::SHIFT),
            1.
        );
    }

    #[test]
    fn independent_actions_consume_disjoint_pairs() {
        let mut taps = Taps::default();
        assert!(!taps.press(0, 0));
        assert!(!taps.press(1, 1));
        assert!(taps.press(0, TAP_INTERVAL));
        assert!(taps.press(1, TAP_INTERVAL + 1));
        assert!(!taps.press(1, TAP_INTERVAL + 2));
        assert!(!taps.press(1, 2 * TAP_INTERVAL + 3));
    }
}
