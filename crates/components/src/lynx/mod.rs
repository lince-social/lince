mod behavior;
mod clip;
mod coat;
pub use coat::{Coat, coat_mask};
mod gait;
mod model;
mod play;
mod render;
mod skeleton;

use behavior::Behavior;
pub use behavior::{Action, Command, Mode, Motion, Posture, Rules, Scene};
pub use gait::Ground;
use model::{Model, Skeleton};
pub use play::{ARRANGEMENT, Objects};
use render::Raster;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    White,
    Ghost,
    Black,
}

pub struct Lynx {
    model: &'static Model,
    brain: Behavior,
    style: Style,
    yaw: f32,
}

impl Default for Lynx {
    fn default() -> Self {
        Self::new(Rules::default(), 0x1137ccfd).unwrap()
    }
}

impl Lynx {
    pub fn new(rules: Rules, seed: u32) -> Result<Self, &'static str> {
        Ok(Self {
            model: Model::get(),
            brain: Behavior::new(rules, seed)?,
            style: Style::White,
            yaw: -0.87,
        })
    }

    pub fn configure(&mut self, rules: Rules) -> Result<(), &'static str> {
        self.brain.configure(self.model, rules)
    }

    pub fn check(&self, cmd: Command) -> Result<(), &'static str> {
        self.brain.check(self.model, cmd)
    }

    pub fn act(&mut self, command: impl Into<Command>) -> Result<(), &'static str> {
        let cmd = command.into();
        self.brain.command(self.model, cmd)?;
        match cmd.action {
            Action::Left => self.yaw -= 0.17,
            Action::Right => self.yaw += 0.17,
            Action::Style => {
                self.style = match self.style {
                    Style::White => Style::Ghost,
                    Style::Ghost => Style::Black,
                    Style::Black => Style::White,
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn set_style(&mut self, style: &str) {
        self.style = match style {
            "ghost" => Style::Ghost,
            "black" => Style::Black,
            _ => Style::White,
        };
    }

    pub fn style(&self) -> &'static str {
        match self.style {
            Style::White => "white",
            Style::Ghost => "ghost",
            Style::Black => "black",
        }
    }

    pub fn rules(&self) -> Rules {
        self.brain.rules()
    }
    pub fn motion(&self) -> Motion {
        self.brain.motion()
    }
    pub fn pending(&self) -> Option<Command> {
        self.brain.pending()
    }
    pub fn contact(&self) -> Option<Action> {
        self.brain.contact()
    }
    pub fn decision_in(&self) -> Option<f64> {
        self.brain.decision_in()
    }
    pub fn paused(&self) -> bool {
        self.brain.paused()
    }
    pub fn scene(&self) -> Scene {
        self.brain.scene(self.model)
    }

    pub fn wake_after(&self) -> Option<Duration> {
        self.brain.delay().map(Duration::from_secs_f64)
    }

    pub fn advance(&mut self, elapsed: Duration) {
        self.brain.advance(self.model, elapsed.as_secs_f64());
    }

    pub fn view(&self) -> Frame {
        Frame {
            scene: self.scene(),
            style: self.style,
            yaw: self.yaw,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub scene: Scene,
    style: Style,
    yaw: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub light: [u8; 3],
    pub dark: [u8; 3],
    pub accent: [u8; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            light: [255; 3],
            dark: [0; 3],
            accent: [99, 102, 241],
        }
    }
}

#[derive(Default)]
pub struct Painter {
    pub palette: Palette,
    pub coat: Option<Coat>,
    pub zoom: f32,
    cached: Option<(Frame, usize, f32, Palette, usize)>,
    raster: Raster,
    pose: Skeleton,
}

impl Painter {
    pub fn preview(&mut self, lie: bool, yaw: f32, edge: usize, rgba: &mut [u8]) {
        let rules = Rules {
            mode: Mode::Static,
            pose: if lie { Posture::Lie } else { Posture::Sit },
            ..Rules::default()
        };
        let mut frame = Lynx::new(rules, 1).unwrap().view();
        frame.yaw = yaw;
        self.draw(frame, edge, rgba);
    }
    pub fn draw(&mut self, frame: Frame, edge: usize, rgba: &mut [u8]) {
        if edge == 0 {
            return;
        }
        let zoom = if self.zoom > 0. {
            self.zoom.clamp(0.5, 3.)
        } else {
            1.
        };
        let coat = self.coat.as_ref().filter(|c| c.valid());
        let key = coat.map(|c| (frame, edge, zoom, self.palette, c.side));
        if let Some(c) = coat
            && key == self.cached
        {
            self.raster.recolor(c, rgba);
            return;
        }
        self.cached = key;
        let model = Model::get();
        let Frame { scene, yaw, style } = frame;
        self.pose
            .perform(model, scene.sample, scene.gaze, scene.blink);
        self.raster.draw(
            model,
            &self.pose,
            scene,
            yaw,
            style,
            self.palette,
            coat,
            zoom,
            edge,
            rgba,
        );
    }
}

#[cfg(test)]
mod tests;
