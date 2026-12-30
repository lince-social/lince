mod ambient;
mod buffer;
mod crowd;
mod tiles;

pub use crowd::{Activity, Walker, draw_walkers};
mod math;
mod model;
mod optics;
mod render;

use std::time::Duration;

use model::Model;
use optics::Framing;
use render::{Pass, Raster, View};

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
    Higher,
    Lower,
    Portrait,
    Light,
    Reflection,
    Sit,
    Reach,
    Stand,
    Reference,
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Sequence,
    Walk,
    Stride,
    Swat,
    Jump,
    LieDown,
    Rest,
    GetUp,
    Idle,
    Sit,
    Seated,
    Rise,
    Reach,
}

pub const REFERENCES: [(usize, f32, f32); 6] = [
    (109, -20.4396, 5.7995),
    (250, 46.2112, 8.0186),
    (185, -93.8266, 1.0388),
    (384, -45.8289, 1.1637),
    (156, 67.6632, 2.5914),
    (429, 39.5500, 13.3341),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub paused: bool,
    pub portrait: bool,
    pub glints: bool,
    pub population: usize,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            paused: false,
            portrait: false,
            glints: true,
            population: 1,
        }
    }
}

impl Viewer {
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Group => {
                self.population = match self.population {
                    1 => 10,
                    10 => 100,
                    100 => 1000,
                    _ => 1,
                };
                self.paused = false;
                self.portrait = false;
            }
            Action::Pause => self.paused = !self.paused,
            Action::Left | Action::Right => (),
            _ => {
                self.population = 1;
                match action {
                    Action::Portrait => self.portrait = !self.portrait,
                    Action::Reflection => self.glints = !self.glints,
                    Action::Light | Action::Higher | Action::Lower => (),
                    Action::Reference => self.paused = true,
                    _ => self.paused = false,
                }
            }
        }
    }
}

pub struct Lynx {
    model: &'static Model,
    raster: Raster,
    motion: Motion,
    viewer: Viewer,
    reference: usize,
    walkers: Vec<Walker>,
    time: f32,
    group_yaw: f32,
    frame: usize,
    view: View,
    remainder: Duration,
}

impl Default for Lynx {
    fn default() -> Self {
        let model = Model::get();
        Self {
            model,
            raster: Raster::default(),
            motion: Motion::Sequence,
            viewer: Viewer::default(),
            reference: 0,
            walkers: Vec::new(),
            time: 0.,
            group_yaw: -1.395,
            frame: model.starts[7] + 39,
            view: View::default(),
            remainder: Duration::ZERO,
        }
    }
}

impl Lynx {
    fn range(&self) -> (usize, usize, Motion) {
        use Motion::*;
        let s = self.model.starts;
        let begin = tiles::STRIDE_START;
        let end = begin + 2 * tiles::STRIDE_LENGTH;
        match self.motion {
            Sequence => (s[0], s[10], Sequence),
            Idle => (s[0], s[1], Idle),
            Walk => (s[9], end, Stride),
            Stride => (begin, end, Stride),
            Swat => (s[2], s[3], Idle),
            Jump => (s[3], s[4], Idle),
            LieDown => (s[4], s[5], Rest),
            Rest => (s[5], s[6], Rest),
            GetUp => (s[6], s[7], Idle),
            Sit => (s[7], s[7] + 23, Seated),
            Seated => (s[7] + 23, s[7] + 43, Seated),
            Rise => (s[7] + 43, s[8], Idle),
            Reach => (s[8], s[9], Idle),
        }
    }

    fn start(&mut self, motion: Motion) {
        self.motion = motion;
        self.frame = self.range().0;
    }

    pub fn act(&mut self, action: Action) {
        self.viewer.apply(action);
        self.view.framing = if self.viewer.portrait {
            Framing::Head
        } else {
            Framing::Animal
        };
        match action {
            Action::Left if self.viewer.population > 1 => {
                self.group_yaw -= std::f32::consts::TAU / tiles::ROTATIONS as f32
            }
            Action::Right if self.viewer.population > 1 => {
                self.group_yaw += std::f32::consts::TAU / tiles::ROTATIONS as f32
            }
            Action::Left => self.view.yaw -= 0.17,
            Action::Right => self.view.yaw += 0.17,
            Action::Higher => self.view.pitch = (self.view.pitch + 0.095).min(0.392),
            Action::Lower => self.view.pitch = (self.view.pitch - 0.095).max(-0.214),
            Action::Portrait | Action::Pause | Action::Group => (),
            Action::Reference => {
                let (frame, yaw, pitch) = REFERENCES[self.reference];
                self.reference = (self.reference + 1) % REFERENCES.len();
                self.seek(frame);
                self.set_orbit(yaw.to_radians(), pitch.to_radians());
            }
            Action::Light => {
                self.view.light = (self.view.light + std::f32::consts::FRAC_PI_4)
                    .rem_euclid(std::f32::consts::TAU)
            }
            Action::Reflection => self.view.strength = if self.viewer.glints { 1. } else { 0. },
            action => {
                self.remainder = Duration::ZERO;
                match action {
                    Action::Play => self.motion = Motion::Sequence,
                    Action::Walk => self.start(Motion::Walk),
                    Action::Reach => self.start(Motion::Reach),
                    Action::Stand => {
                        let s = self.model.starts;
                        if (s[4]..s[6]).contains(&self.frame) {
                            self.start(Motion::GetUp)
                        } else if (s[7]..s[8]).contains(&self.frame) {
                            self.start(Motion::Rise)
                        } else {
                            self.start(Motion::Idle)
                        }
                    }
                    Action::Sit => {
                        let s = self.model.starts;
                        self.start(if (s[7]..s[7] + 43).contains(&self.frame) {
                            Motion::Rise
                        } else {
                            Motion::Sit
                        });
                    }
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

    pub fn frame(&self) -> usize {
        self.frame + 1
    }

    pub fn frame_count(&self) -> usize {
        self.model.starts[10]
    }

    pub fn seek(&mut self, frame: usize) -> bool {
        if !(1..=self.frame_count()).contains(&frame) {
            return false;
        }
        self.frame = frame - 1;
        self.viewer.paused = true;
        self.viewer.population = 1;
        self.motion = Motion::Sequence;
        self.remainder = Duration::ZERO;
        true
    }

    pub fn follow(&mut self, actor: Walker) {
        let offset = match actor.activity {
            Activity::Standing => 0,
            Activity::Resting => 249,
            Activity::Walking(phase) => {
                tiles::STRIDE_START
                    + (phase.rem_euclid(1.) * tiles::STRIDE_LENGTH as f32).round() as usize
                        % tiles::STRIDE_LENGTH
            }
        };
        self.frame = offset;
        self.motion = match actor.activity {
            Activity::Standing => Motion::Idle,
            Activity::Resting => Motion::Rest,
            Activity::Walking(_) => Motion::Stride,
        };
        self.viewer.population = 1;
        self.remainder = Duration::ZERO;
        self.set_orbit(actor.yaw, 0.158);
    }

    pub fn joint(&self, name: &str) -> Option<[[f32; 3]; 2]> {
        self.model.joint(self.frame, name)
    }

    pub fn set_orbit(&mut self, yaw: f32, pitch: f32) {
        if yaw.is_finite() && pitch.is_finite() {
            self.view.yaw = yaw.rem_euclid(std::f32::consts::TAU);
            self.view.pitch = pitch.clamp(-0.214, 0.392);
        }
    }

    pub fn set_key_light(&mut self, azimuth: f32) {
        if azimuth.is_finite() {
            self.view.light = azimuth.rem_euclid(std::f32::consts::TAU);
        }
    }

    pub fn set_reflection(&mut self, strength: f32) {
        if strength.is_finite() {
            self.view.strength = strength.clamp(0., 1.);
            self.viewer.glints = self.view.strength > 0.;
        }
    }

    pub fn paused(&self) -> bool {
        self.viewer.paused
    }

    pub fn advance(&mut self, elapsed: Duration) {
        if self.viewer.paused {
            return;
        }
        let elapsed = elapsed.min(Duration::from_millis(250));
        if self.viewer.population > 1 {
            self.time += elapsed.as_secs_f32();
            return;
        }
        self.remainder += elapsed;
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
        if self.viewer.population > 1 {
            rgba[..4 * edge * edge].fill(0);
            crowd::roam(
                &mut self.walkers,
                self.viewer.population,
                self.time,
                self.group_yaw,
                edge,
            );
            draw_walkers(&self.walkers, edge, edge, rgba);
            return;
        }
        self.view.pass = if edge <= tiles::LEVELS[0] && !self.viewer.portrait {
            Pass::Atlas
        } else if self.paused() {
            Pass::Still
        } else {
            Pass::Motion
        };
        self.raster
            .draw(self.model, self.frame, self.view, edge, rgba);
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
    fn sequence_includes_the_snow_walk_before_looping() {
        let mut l = Lynx::default();
        let starts = l.model.starts;
        let tick = Duration::from_secs_f64(1.0 / l.model.fps as f64);
        for i in [7, 8, 9, 10] {
            l.frame = starts[i] - 1;
            l.advance(tick);
            assert_eq!(l.frame, starts[i] % starts[10]);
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
            (Action::Reach, Motion::Idle),
            (Action::Sit, Motion::Seated),
            (Action::Sit, Motion::Idle),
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

    #[test]
    fn six_held_views_follow_one_skeleton() {
        let mut lynx = Lynx::default();
        assert!(!lynx.seek(0));
        assert!(!lynx.seek(lynx.frame_count() + 1));
        for (frame, yaw, pitch) in REFERENCES {
            lynx.act(Action::Reference);
            lynx.advance(Duration::from_millis(125));
            assert_eq!(lynx.frame(), frame);
            assert!(lynx.paused());
            assert!((lynx.view.yaw.cos() - yaw.to_radians().cos()).abs() < 1e-5);
            assert!((lynx.view.pitch - pitch.to_radians()).abs() < 1e-5);
            for joint in ["head", "vibrissa_L", "forepaw_L", "hindpaw_R"] {
                let [a, b] = lynx.joint(joint).unwrap();
                assert!(a.into_iter().chain(b).all(f32::is_finite));
                assert_ne!(a, b);
            }
            assert_eq!(lynx.joint("unknown"), None);
            for action in [
                Action::Portrait,
                Action::Higher,
                Action::Light,
                Action::Reflection,
                Action::Lower,
                Action::Portrait,
            ] {
                lynx.act(action);
                assert!(lynx.paused());
                assert_eq!(lynx.frame(), frame);
            }
        }
        lynx.act(Action::Reference);
        assert_eq!(lynx.frame(), REFERENCES[0].0);
    }

    #[test]
    fn distant_walkers_use_clipped_premultiplied_tiles() {
        let mut pixels = vec![0; 4 * 193 * 121];
        let walker = Walker {
            center: [96.5, 60.5],
            size: 92.,
            yaw: 0.,
            activity: Activity::Walking(0.),
        };
        draw_walkers(&[walker], 193, 121, &mut pixels);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 220)
                .count()
                > 100
        );
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|&c| c <= p[3]))
        );
        let original = pixels.clone();
        pixels.fill(0);
        draw_walkers(
            &[Walker {
                yaw: std::f32::consts::TAU,
                activity: Activity::Walking(1.),
                ..walker
            }],
            193,
            121,
            &mut pixels,
        );
        assert_eq!(original, pixels);
        for activity in [
            Activity::Standing,
            Activity::Resting,
            Activity::Walking(0.3),
        ] {
            pixels.fill(0);
            let cats = [
                Walker {
                    center: [0., 70.],
                    size: 64.,
                    activity,
                    ..walker
                },
                Walker {
                    center: [191., 60.],
                    size: 31.,
                    activity,
                    ..walker
                },
            ];
            draw_walkers(&cats, 193, 121, &mut pixels);
            assert!(pixels.iter().any(|&v| v != 0));
            let stored = pixels.clone();
            for center in [
                [-47., 0.],
                [250., 60.],
                [f32::NAN, 0.],
                [70., -47.],
                [0., 177.],
            ] {
                draw_walkers(&[Walker { center, ..walker }], 193, 121, &mut pixels);
            }
            assert_eq!(stored, pixels);
        }
    }

    #[test]
    fn walkers_can_be_inspected_at_the_same_phase() {
        let mut l = Lynx::default();
        let tick = Duration::from_secs_f64(1. / 24.);
        for activity in [
            Activity::Standing,
            Activity::Resting,
            Activity::Walking(0.5),
        ] {
            l.act(Action::Group);
            l.follow(Walker {
                center: [30., 30.],
                size: 60.,
                activity,
                yaw: 0.84,
            });
            assert_eq!(l.viewer.population, 1);
            assert!((l.view.yaw - 0.84).abs() < 0.001);
            assert_eq!(
                l.frame(),
                match activity {
                    Activity::Standing => 1,
                    Activity::Resting => 250,
                    _ => 522,
                }
            );
        }
        for _ in 0..58 {
            l.advance(tick);
        }
        assert_eq!(l.frame(), 522);
        l.act(Action::Walk);
        for _ in 0..114 {
            l.advance(tick);
        }
        assert_eq!(l.frame(), 507);
    }

    #[test]
    fn group_can_stop_and_return_to_one() {
        let mut l = Lynx::default();
        let mut pixels = vec![0; 4 * 256 * 256];
        for n in [10, 100, 1000] {
            l.act(Action::Group);
            l.advance(Duration::from_millis(84));
            l.draw(256, &mut pixels);
            assert_eq!(l.walkers.len(), n);
            let before = pixels.clone();
            l.act(Action::Pause);
            l.advance(Duration::from_millis(150));
            l.draw(256, &mut pixels);
            assert_eq!(before, pixels);
            l.act(Action::Right);
            l.draw(256, &mut pixels);
            assert_ne!(before, pixels);
        }
        l.act(Action::Swat);
        assert_eq!(l.viewer.population, 1);
        assert!(!l.paused());
    }
}

#[cfg(test)]
mod bench;
