mod render;

use std::time::Duration;

use render::{Model, Raster};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Walk,
    Swat,
    Jump,
    Rest,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Sequence,
    Walk,
    Swat,
    Jump,
    LieDown,
    Rest,
    GetUp,
    Idle,
}

pub struct Lynx {
    model: &'static Model,
    raster: Raster,
    motion: Motion,
    paused: bool,
    frame: usize,
    yaw: f32,
    remainder: Duration,
}

impl Default for Lynx {
    fn default() -> Self {
        let model = Model::get();
        Self {
            model,
            raster: Raster::default(),
            motion: Motion::Sequence,
            paused: false,
            frame: (model.starts[1] + model.fps * 3 / 2).min(model.starts[2] - 1),
            yaw: -0.31,
            remainder: Duration::ZERO,
        }
    }
}

impl Lynx {
    fn range(&self) -> (usize, usize, Motion) {
        use Motion::*;
        let s = self.model.starts;
        match self.motion {
            Sequence => (s[0], s[9], Sequence),
            Idle => (s[0], s[1], Idle),
            Walk => (s[1], s[2], Walk),
            Swat => (s[2], s[3], Idle),
            Jump => (s[3], s[4], Idle),
            LieDown => (s[4], s[5], Rest),
            Rest => (s[5], s[6], Rest),
            GetUp => (s[6], s[7], Idle),
        }
    }

    fn start(&mut self, motion: Motion) {
        self.motion = motion;
        self.frame = self.range().0;
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Left => self.yaw -= 0.17,
            Action::Right => self.yaw += 0.17,
            Action::Pause => self.paused = !self.paused,
            action => {
                self.paused = false;
                self.remainder = Duration::ZERO;
                match action {
                    Action::Play => self.motion = Motion::Sequence,
                    Action::Walk => self.start(Motion::Walk),
                    Action::Swat => self.start(Motion::Swat),
                    Action::Jump => self.start(Motion::Jump),
                    Action::Rest => {
                        let down =
                            (self.model.starts[4]..self.model.starts[6]).contains(&self.frame);
                        self.start(if down { Motion::GetUp } else { Motion::LieDown });
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn advance(&mut self, elapsed: Duration) {
        if self.paused {
            return;
        }
        self.remainder += elapsed.min(Duration::from_millis(250));
        let tick = Duration::from_secs_f64(1.0 / self.model.fps as f64);
        while self.remainder >= tick {
            self.remainder -= tick;
            self.frame += 1;
            let (_, end, next) = self.range();
            if self.frame >= end {
                self.start(next);
            }
        }
    }

    pub fn draw(&mut self, edge: usize, rgba: &mut [u8]) {
        if edge == 0 {
            return;
        }
        self.raster
            .draw(self.model, self.frame, self.yaw, edge, rgba);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_holds_the_pose_while_the_view_can_turn() {
        let mut l = Lynx::default();
        l.act(Action::Pause);
        let mut pixels = vec![0; 192 * 192 * 4];
        l.draw(192, &mut pixels);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count()
                > 4_000
        );
        let original = pixels.clone();
        l.advance(Duration::from_secs(1));
        l.draw(192, &mut pixels);
        assert_eq!(original, pixels);
        l.act(Action::Right);
        l.draw(192, &mut pixels);
        assert_ne!(original, pixels);
    }

    #[test]
    fn sequence_includes_both_new_actions_before_looping() {
        let mut l = Lynx::default();
        let starts = l.model.starts;
        let tick = Duration::from_secs_f64(1.0 / l.model.fps as f64);
        for i in [7, 8, 9] {
            l.frame = starts[i] - 1;
            l.advance(tick);
            assert_eq!(l.frame, starts[i] % starts[9]);
            assert_eq!(l.motion, Motion::Sequence);
        }
        l.start(Motion::GetUp);
        l.frame = starts[7] - 1;
        l.advance(tick);
        assert_eq!(l.motion, Motion::Idle);
    }

    #[test]
    fn transitions_play_once_and_rest_holds_until_get_up() {
        let mut l = Lynx::default();
        for (action, expected) in [
            (Action::Jump, Motion::Idle),
            (Action::Swat, Motion::Idle),
            (Action::Rest, Motion::Rest),
            (Action::Rest, Motion::Idle),
        ] {
            l.act(action);
            for _ in 0..10 {
                l.advance(Duration::from_millis(250));
            }
            assert_eq!(l.motion, expected);
        }
    }
}
