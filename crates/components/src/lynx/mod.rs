mod model;
mod render;

use model::{Model, Skeleton};
use render::{Framing, Raster};
use std::time::Duration;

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
    Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    White,
    Ice,
    Black,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Sequence,
    SetOff,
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
    pose: Skeleton,
    style: Style,
    motion: Motion,
    after_rise: Motion,
    paused: bool,
    frame: f64,
    yaw: f32,
    transition: f32,
    previous: Framing,
}

impl Default for Lynx {
    fn default() -> Self {
        let model = Model::get();
        Self {
            model,
            raster: Raster::default(),
            pose: Skeleton::default(),
            style: Style::White,
            motion: Motion::Walk,
            after_rise: Motion::Idle,
            paused: false,
            frame: (model.begin + 17) as f64,
            yaw: -0.87,
            transition: 1.,
            previous: Framing::default(),
        }
    }
}

impl Lynx {
    fn range(&self) -> (usize, usize, Motion) {
        use Motion::*;
        let s = self.model.starts;
        match self.motion {
            Sequence => (s[0], s[10], Sequence),
            Idle => (s[0], s[1], Idle),
            SetOff => (s[9], self.model.begin, Walk),
            Walk => (self.model.begin, self.model.end, Walk),
            Swat => (s[2], s[3], Idle),
            Jump => (s[3], s[4], Idle),
            LieDown => (s[4], s[5], Rest),
            Rest => (s[5], s[6], Rest),
            GetUp => (s[6], s[7], self.after_rise),
        }
    }

    fn sample(&mut self) -> Framing {
        let t = self.transition;
        let amount = t * t * (3. - 2. * t);
        self.pose.sample(self.model, self.frame as f32, amount);
        self.previous
            .blend(Framing::at(self.model, self.frame as f32), amount)
    }

    fn switch(&mut self, motion: Motion) {
        self.previous = self.sample();
        self.pose.hold();
        self.transition = 0.;
        self.motion = motion;
        self.frame = self.range().0 as f64;
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Left => self.yaw -= 0.17,
            Action::Right => self.yaw += 0.17,
            Action::Pause => self.paused = !self.paused,
            Action::Style => {
                self.style = match self.style {
                    Style::White => Style::Ice,
                    Style::Ice => Style::Black,
                    Style::Black => Style::White,
                }
            }
            Action::Play => {
                self.paused = false;
                self.motion = Motion::Sequence;
            }
            _ => {
                self.paused = false;
                let next = match action {
                    Action::Walk => Motion::SetOff,
                    Action::Jump => Motion::Jump,
                    Action::Swat => Motion::Swat,
                    Action::Rest => Motion::LieDown,
                    _ => unreachable!(),
                };
                let s = &self.model.starts;
                if (s[4]..s[7]).contains(&(self.frame as usize)) {
                    self.after_rise = if next == Motion::LieDown {
                        Motion::Idle
                    } else {
                        next
                    };
                    if self.motion != Motion::GetUp {
                        self.switch(Motion::GetUp);
                    }
                } else if next != Motion::SetOff
                    || !matches!(self.motion, Motion::SetOff | Motion::Walk)
                {
                    self.switch(next);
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
        let seconds = elapsed.as_secs_f64().min(0.25);
        self.transition = (self.transition + seconds as f32 / 0.16).min(1.);
        self.frame += seconds * self.model.fps as f64;
        let (_, end, next) = self.range();
        if self.frame >= end as f64 {
            self.motion = next;
            self.frame = self.frame - end as f64 + self.range().0 as f64;
        }
    }

    pub fn draw(&mut self, edge: usize, rgba: &mut [u8]) {
        if edge == 0 {
            return;
        }
        let framing = self.sample();
        self.raster.draw(
            self.model, &self.pose, framing, self.yaw, self.style, edge, rgba,
        );
    }
}

#[cfg(test)]
mod tests;
