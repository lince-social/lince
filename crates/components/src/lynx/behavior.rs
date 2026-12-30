use super::gait::{
    Ground, Sample, Walk, add, bearing, facing, length, rotate, scale, smooth, sub, turn,
};
use super::play::{self, Objects, Rolling};
use super::skeleton::Rig;
use std::f32::consts::FRAC_PI_2;

macro_rules! names {
    ($kind:ident { $($key:ident = $value:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $kind { $($key),+ }

        impl $kind {
            pub const ALL: &'static [Self] = &[$(Self::$key),+];

            pub fn name(self) -> &'static str {
                match self { $(Self::$key => $value),+ }
            }
        }

        impl std::str::FromStr for $kind {
            type Err = &'static str;
            fn from_str(name: &str) -> Result<Self, Self::Err> {
                match name { $($value => Ok(Self::$key),)+ _ => Err(concat!("Unknown lynx ",stringify!($kind))) }
            }
        }
    }
}

names!(Mode { Home="home", Roam="roam", Quiet="quiet", Static="static", Directed="directed" });
names!(Posture { Stand="stand", Sit="sit", Lie="lie" });
names!(Motion {
    Standing="standing", Sitting="sitting", Lying="lying",
    Lowering="lying_down", Rising="getting_up", Seating="sitting_down", StandingUp="standing_up",
    Walking="walking", Swat="swatting", Jump="jumping", Reach="reaching", Mind="moving_object", Sequence="sequence"
});
names!(Action {
    Stand="stand", Sit="sit", Lie="lie", Walk="walk", Move="move",
    LookLeft="look_left", LookRight="look_right", Forward="look_ahead",
    Swat="swat", Jump="jump", Reach="reach", Push="push", Pull="pull", MindPush="mind_push", MindPull="mind_pull",
    Pause="pause", Resume="resume", Left="turn_left", Right="turn_right", Style="style", Play="sequence"
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Command {
    pub action: Action,
    pub target: Option<Ground>,
    pub object: Option<u8>,
}

impl From<Action> for Command {
    fn from(action: Action) -> Self {
        Self {
            action,
            target: None,
            object: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    pub mode: Mode,
    pub pose: Posture,
    pub hold_seconds: [f32; 2],
    pub glance_seconds: [f32; 2],
    pub weights: [u8; 3],
    pub radius: f32,
    pub paw: bool,
    pub mind: bool,
    pub objects: Objects,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            mode: Mode::Home,
            pose: Posture::Stand,
            hold_seconds: [45., 150.],
            glance_seconds: [8., 32.],
            weights: [90, 7, 3],
            radius: 3.8,
            paw: true,
            mind: true,
            objects: Objects::default(),
        }
    }
}

impl Rules {
    pub fn validate(self) -> Result<Self, &'static str> {
        for [low, high] in [self.hold_seconds, self.glance_seconds] {
            if !(1. ..=86400.).contains(&low) || !(low..=86400.).contains(&high) {
                return Err("Give ordered times between one second and a day");
            }
        }
        if self.weights.map(u16::from).iter().sum::<u16>() != 100 {
            return Err("Still, walk and interact weights must total 100");
        }
        if !(2.5..=12.).contains(&self.radius) {
            return Err("The home radius must be 2.5 to 12 metres");
        }
        Ok(self)
    }

    fn initial(&self) -> Posture {
        if self.mode == Mode::Quiet && self.pose == Posture::Stand {
            Posture::Sit
        } else {
            self.pose
        }
    }

    pub fn accepts(&self, cmd: Command) -> Result<(), &'static str> {
        use Action::*;
        if matches!(cmd.action, Push | Pull | MindPush | MindPull) {
            if cmd.object.unwrap_or(0) as usize >= self.objects.positions().len() {
                return Err("Choose a play object on this lynx's map");
            }
        } else if cmd.object.is_some() {
            return Err("Only paw or mind actions take an object");
        }
        if (cmd.action == Move) != cmd.target.is_some() {
            return Err("Only move takes a destination [x, y] in metres");
        }
        if let Some(to) = cmd.target {
            if !to.iter().all(|x| x.is_finite())
                || (self.mode == Mode::Home && length(to) > self.radius)
            {
                return Err("Destination outside the home perimeter");
            }
        }
        match cmd.action {
            Left | Right | Style | Pause | Resume => Ok(()),
            _ if self.mode == Mode::Static => Err("Set the static pose or choose an active mode"),
            Stand | Sit | Lie | LookLeft | LookRight | Forward => Ok(()),
            _ if self.mode == Mode::Quiet => Err("Quiet mode only changes posture and gaze"),
            Push | Pull if !self.paw => Err("Paw contact is off"),
            MindPush | MindPull if !self.mind => Err("Mind control is off"),
            _ => Ok(()),
        }
    }
}

impl Motion {
    pub fn posture(self) -> Option<Posture> {
        match self {
            Self::Standing => Some(Posture::Stand),
            Self::Sitting => Some(Posture::Sit),
            Self::Lying => Some(Posture::Lie),
            _ => None,
        }
    }
}

impl From<Posture> for Motion {
    fn from(p: Posture) -> Self {
        match p {
            Posture::Stand => Self::Standing,
            Posture::Sit => Self::Sitting,
            Posture::Lie => Self::Lying,
        }
    }
}

impl From<Posture> for Action {
    fn from(p: Posture) -> Self {
        match p {
            Posture::Stand => Self::Stand,
            Posture::Sit => Self::Sit,
            Posture::Lie => Self::Lie,
        }
    }
}

#[derive(Clone, Copy)]
struct Chance(u32);

impl Chance {
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / 16777216.
    }

    fn between(&mut self, [a, b]: [f32; 2]) -> f32 {
        a + (b - a) * self.next()
    }

    fn side(&mut self) -> f32 {
        if self.next() < 0.5 { 1. } else { -1. }
    }
}

#[derive(Clone, Copy, Default)]
struct Attention {
    age: f32,
    stay: f32,
    angle: f32,
    blink: bool,
}

impl Attention {
    fn span(self) -> f32 {
        if self.angle == 0. {
            0.27
        } else {
            self.stay + 1.15
        }
    }

    fn pose(self) -> (f32, f32) {
        let t = self.age;
        let gaze = self.angle * smooth(t / 0.47) * smooth((self.span() - t) / 0.68);
        let blink = if self.blink {
            smooth(t / 0.094) * smooth((0.263 - t) / 0.129)
        } else {
            0.
        };
        (gaze, blink)
    }

    fn finish(&mut self) {
        if self.angle != 0. {
            self.stay = self.stay.min((self.age - 0.47).max(0.));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scene {
    pub sample: Sample,
    pub position: Ground,
    pub heading: f32,
    pub gaze: f32,
    pub blink: f32,
    pub objects: Objects,
    pub active: Option<u8>,
    pub mind_active: bool,
    pub lift: f32,
    pub distance_view: f32,
    pub show_objects: bool,
}

pub struct Behavior {
    rules: Rules,
    rng: Chance,
    motion: Motion,
    pending: Option<Command>,
    contact: Option<Action>,
    start: Ground,
    heading: f32,
    objects: Objects,
    active: Option<u8>,
    rolling: Rolling,
    route: Option<Walk>,
    attention: Option<Attention>,
    glance_in: f64,
    decide_in: f64,
    time: f64,
    span: f64,
    paused: bool,
}

impl Behavior {
    pub fn new(rules: Rules, seed: u32) -> Result<Self, &'static str> {
        let mut b = Self {
            rules: rules.validate()?,
            rng: Chance(seed.max(1)),
            motion: rules.pose.into(),
            pending: None,
            contact: None,
            start: [0., 0.],
            heading: 0.,
            objects: rules.objects,
            active: None,
            rolling: Rolling::default(),
            route: None,
            attention: None,
            glance_in: 0.,
            decide_in: 0.,
            time: 0.,
            span: 0.,
            paused: false,
        };
        b.rng.next();
        b.settle(rules.initial());
        Ok(b)
    }

    pub fn rules(&self) -> Rules {
        self.rules
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn motion(&self) -> Motion {
        self.motion
    }
    pub fn pending(&self) -> Option<Command> {
        self.pending
    }
    pub fn contact(&self) -> Option<Action> {
        self.contact
    }
    pub fn decision_in(&self) -> Option<f64> {
        (self.motion.posture().is_some() && self.decide_in.is_finite())
            .then_some(self.decide_in.max(0.))
    }

    fn settle(&mut self, pose: Posture) {
        self.motion = pose.into();
        self.time = 0.;
        self.contact = None;
        self.active = None;
        self.route = None;
        self.attention = None;
        if matches!(self.rules.mode, Mode::Static | Mode::Directed) {
            self.decide_in = f64::INFINITY;
            self.glance_in = f64::INFINITY;
        } else {
            let factor = match pose {
                Posture::Stand => 1.,
                Posture::Sit => 1.36,
                Posture::Lie => 2.25,
            };
            self.decide_in = self.rng.between(self.rules.hold_seconds) as f64 * factor;
            self.glance_in = self.rng.between(self.rules.glance_seconds) as f64;
        }
    }

    pub fn configure(&mut self, score: &Rig, rules: Rules) -> Result<(), &'static str> {
        let old = self.rules;
        let rules = rules.validate()?;
        let current = self.scene(score);
        if rules.objects != old.objects {
            if self.contact.is_some() && rules.mode != Mode::Static {
                return Err("Wait for play to finish before replacing objects");
            }
            self.objects = rules.objects;
            self.active = None;
            self.rolling.clear_velocity();
        }
        self.rules = rules;
        if old.mode != rules.mode
            || old.pose != rules.pose
            || old.objects != rules.objects
            || self.pending.is_some_and(|cmd| rules.accepts(cmd).is_err())
        {
            self.pending = None;
            if self.contact.is_none() {
                self.active = None;
            }
        }
        let pose = rules.initial();
        if rules.mode == Mode::Static {
            self.start = current.position;
            self.heading = current.heading;
            if rules.objects == old.objects {
                self.objects = current.objects;
            }
            self.settle(rules.pose);
        } else if rules.mode == Mode::Home && length(current.position) > rules.radius {
            self.request(score, Action::Walk.into());
        } else if old.mode != rules.mode || old.pose != rules.pose {
            self.request(score, Action::from(pose).into());
        } else if let Some(p) = self.motion.posture() {
            self.settle(p);
        }
        Ok(())
    }

    pub fn check(&self, score: &Rig, cmd: Command) -> Result<(), &'static str> {
        self.rules.accepts(cmd)?;
        if matches!(cmd.action, Action::Push | Action::Pull)
            && self.rules.mode == Mode::Home
            && self.pick(cmd.object, true).is_none()
        {
            return Err(
                "The object is beyond the home range. Pull it closer by mind or choose Roam.",
            );
        }
        if let Some(p) = cmd.target {
            let d = length(sub(p, self.scene(score).position));
            if !(0.5..=11.5).contains(&d) || self.motion.posture().is_none() {
                return Err("Move from a settled pose to a point 0.5 to 11.5 metres away");
            }
        }
        Ok(())
    }

    pub fn command(&mut self, score: &Rig, cmd: Command) -> Result<(), &'static str> {
        self.check(score, cmd)?;
        match cmd.action {
            Action::Pause => self.paused = true,
            Action::Resume => self.paused = false,
            Action::Left | Action::Right | Action::Style => {}
            _ => {
                self.paused = false;
                self.request(score, cmd);
            }
        }
        Ok(())
    }

    fn request(&mut self, score: &Rig, cmd: Command) {
        if self.motion.posture().is_none() || self.attention.is_some() {
            self.pending = Some(cmd);
            if let Some(attention) = &mut self.attention {
                attention.finish();
            }
        } else {
            self.begin(score, cmd);
        }
    }

    fn glance(&mut self, angle: f32) {
        self.attention = Some(Attention {
            angle,
            age: 0.,
            stay: self.rng.between([0.93, 3.6]),
            blink: angle == 0. || self.rng.next() < 0.43,
        });
    }

    fn radius(&self) -> Option<f32> {
        (self.rules.mode == Mode::Home).then_some(self.rules.radius)
    }

    fn pick(&self, id: Option<u8>, paw: bool) -> Option<u8> {
        let i = id.or_else(|| self.objects.nearest(self.start))?;
        if paw
            && self
                .radius()
                .is_some_and(|r| length(self.objects.get(i)) > r + length(play::ARRANGEMENT[0]))
        {
            return None;
        }
        Some(i)
    }

    fn decision(&mut self) -> Action {
        let [idle, walk, _] = self.rules.weights;
        let roll = 100. * self.rng.next();
        if self.rules.mode == Mode::Quiet {
            return if self.motion == Motion::Sitting {
                Action::Lie
            } else {
                Action::Sit
            };
        }
        if roll >= idle as f32 {
            if roll < (idle + walk) as f32 {
                return Action::Walk;
            }
            let Some(i) = self.pick(None, false) else {
                return self.motion.posture().unwrap().into();
            };
            let distance = length(sub(self.start, self.objects.get(i)));
            let can_reach = self.rules.paw && self.pick(Some(i), true).is_some();
            let mind = self.rules.mind && (!can_reach || distance > 7.5 || self.rng.next() < 0.38);
            let near = distance < 0.77;
            if mind {
                return if near {
                    Action::MindPush
                } else {
                    Action::MindPull
                };
            }
            if can_reach && distance < 12. {
                return if self.rng.next() < 0.54 {
                    Action::Push
                } else {
                    Action::Pull
                };
            }
        }
        match self.rng.next() {
            x if x < 0.29 => self.motion.posture().unwrap().into(),
            x if x < 0.61 => Action::Lie,
            x if x < 0.81 => Action::Sit,
            _ => Action::Stand,
        }
    }

    fn start_motion(&mut self, score: &Rig, motion: Motion) {
        self.motion = motion;
        self.time = 0.;
        let (a, b) = self.frames(score);
        self.span = (b - a) as f64 / score.fps as f64;
        if let Some(walk) = &self.route {
            self.span = walk.duration as f64;
        }
    }

    fn begin(&mut self, score: &Rig, cmd: Command) {
        use Action::*;
        let pose = self.motion.posture().unwrap();
        if matches!(cmd.action, LookLeft | LookRight | Forward) {
            if cmd.action != Forward {
                self.glance(if cmd.action == LookLeft { 0.48 } else { -0.48 });
            }
        } else if cmd.action == Action::from(pose) {
            self.settle(pose);
        } else if pose != Posture::Stand {
            self.pending = Some(cmd);
            self.start_motion(
                score,
                if pose == Posture::Lie {
                    Motion::Rising
                } else {
                    Motion::StandingUp
                },
            );
        } else {
            match cmd.action {
                Sit => self.start_motion(score, Motion::Seating),
                Lie => self.start_motion(score, Motion::Lowering),
                Swat => {
                    let reach = play::reach(self.start, self.heading);
                    if self.rules.paw
                        && let Some(i) = self.objects.nearest(reach)
                        && length(sub(self.objects.get(i), reach)) < 0.075
                    {
                        self.contact = Some(Action::Push);
                        self.active = Some(i);
                    }
                    self.start_motion(score, Motion::Swat);
                }
                Reach => self.start_motion(score, Motion::Reach),
                Jump => self.start_motion(score, Motion::Jump),
                Play => self.start_motion(score, Motion::Sequence),
                Move | Walk => {
                    let (goal, dir) = cmd
                        .target
                        .map(|p| (p, bearing(sub(p, self.start))))
                        .unwrap_or_else(|| self.destination());
                    self.walk(score, goal, dir);
                }
                Push | Pull => {
                    let Some(id) = self.pick(cmd.object, true) else {
                        return;
                    };
                    let ball = self.objects.get(id);
                    self.active = Some(id);
                    if length(sub(ball, play::reach(self.start, self.heading))) < 0.075 {
                        self.contact = Some(cmd.action);
                        self.start_motion(score, Motion::Swat);
                    } else {
                        let delta = sub(ball, self.start);
                        let mut angle = bearing(delta);
                        if length(delta) < 0.93 {
                            angle += self.rng.side() * 1.35;
                        }
                        let arm = length(play::ARRANGEMENT[0]);
                        let mut goal = sub(ball, scale(facing(angle), arm));
                        if self.radius().is_some_and(|r| length(goal) > r) {
                            angle = bearing(ball);
                            goal = sub(ball, scale(facing(angle), arm));
                        }
                        self.pending = Some(Command {
                            object: Some(id),
                            ..cmd
                        });
                        self.walk(score, goal, angle - bearing(play::ARRANGEMENT[0]));
                    }
                }
                MindPush | MindPull => {
                    self.active = self.pick(cmd.object, false);
                    self.contact = Some(cmd.action);
                    self.start_motion(score, Motion::Mind);
                }
                _ => unreachable!(),
            }
        }
    }

    fn walk(&mut self, score: &Rig, goal: Ground, dir: f32) {
        let radius = self.radius();
        self.rolling = Rolling::default();
        self.route = Some(Walk::new(
            score,
            self.start,
            self.heading,
            goal,
            dir,
            radius,
        ));
        self.start_motion(score, Motion::Walking);
    }

    fn destination(&mut self) -> (Ground, f32) {
        let r = self.rules.radius;
        let d = length(self.start);
        if self.rules.mode != Mode::Home {
            let heading = self.heading + self.rng.between([-1.11, 1.11]);
            let goal = add(
                self.start,
                scale(facing(heading), self.rng.between([3.2, 7.7])),
            );
            return (goal, heading + self.rng.between([-0.91, 0.91]));
        }
        let range = self.rng.between([0.75, 0.91]) * r;
        if d < 0.31 * r {
            let angle = self.heading + self.rng.side() * self.rng.between([0.4, 0.78]);
            return (scale(facing(angle), range), angle);
        }
        let radial = bearing(self.start);
        let side = if turn(radial, self.heading) >= 0. {
            1.
        } else {
            -1.
        };
        let angle = radial + side * self.rng.between([3.4, 5.9]).min(1.73 * range) / range;
        (scale(facing(angle), range), angle + side * FRAC_PI_2)
    }

    fn frames(&self, score: &Rig) -> (usize, usize) {
        use Motion::*;
        let s = score.starts;
        let sit = s[7] + 27;
        match self.motion {
            Standing | Mind => (0, 48),
            Sitting => (sit, sit),
            Lying => (s[5], s[5]),
            Lowering => (s[4], s[5]),
            Rising => (s[6], s[7]),
            Seating => (s[7], sit),
            StandingUp => (sit, s[8]),
            Swat => (s[2], s[3]),
            Jump => (s[3], s[4]),
            Reach => (s[8], s[9]),
            Walking => (s[9], s[10]),
            Sequence => (0, s[10]),
        }
    }

    fn complete(&mut self, score: &Rig) {
        let landed = self.scene(score);
        let outside = self.motion == Motion::Walking
            && self
                .radius()
                .is_some_and(|r| length(landed.position) > r + 0.001);
        self.objects = landed.objects;
        self.start = landed.position;
        self.heading = landed.heading;
        self.settle(match self.motion {
            Motion::Lowering => Posture::Lie,
            Motion::Seating => Posture::Sit,
            _ => Posture::Stand,
        });
        if outside {
            let (home, heading) = self.destination();
            if self.pending.is_some_and(|cmd| cmd.action == Action::Walk) {
                self.pending = None;
            }
            self.walk(score, home, heading);
        } else if let Some(cmd) = self.pending.take() {
            self.begin(score, cmd);
        }
    }

    pub fn delay(&self) -> Option<f64> {
        if self.paused {
            return None;
        }
        if let Some(look) = self.attention {
            return Some(if look.age >= 0.47 {
                (look.stay + 0.47 - look.age).max(0.) as f64
            } else {
                0.
            });
        }
        if self.motion.posture().is_none() {
            return Some(0.);
        }
        let delay = self.decide_in.min(self.glance_in);
        delay.is_finite().then_some(delay.max(0.))
    }

    pub fn advance(&mut self, score: &Rig, elapsed: f64) {
        if self.paused || !elapsed.is_finite() {
            return;
        }
        let mut remaining = elapsed.clamp(0., 86400.);
        while remaining > 0. {
            if self.motion.posture().is_none() {
                let dt = remaining.min(self.span - self.time);
                remaining -= dt;
                self.time += dt;
                if let Some(path) = &self.route
                    && self.rules.paw
                    && !self.objects.positions().is_empty()
                {
                    let radius = self.radius();
                    self.rolling.step(
                        score,
                        path,
                        self.time as f32,
                        &mut self.objects,
                        self.active,
                        radius,
                    );
                }
                if self.time >= self.span - 1e-9 {
                    self.complete(score);
                }
            } else if let Some(look) = &mut self.attention {
                let span = look.span() as f64;
                let dt = remaining.min((span - look.age as f64).max(0.));
                remaining -= dt;
                self.decide_in -= dt;
                look.age += dt as f32;
                if look.age as f64 >= span - 1e-6 {
                    self.attention = None;
                    if self.rules.mode != Mode::Directed {
                        self.glance_in = self.rng.between(self.rules.glance_seconds) as f64;
                    }
                    if let Some(cmd) = self.pending.take() {
                        self.begin(score, cmd);
                    }
                }
            } else {
                let dt = remaining.min(self.decide_in.min(self.glance_in).max(0.));
                self.decide_in -= dt;
                self.glance_in -= dt;
                remaining -= dt;
                if self.decide_in <= 0. {
                    let cmd = self.decision();
                    self.begin(score, cmd.into());
                } else if self.glance_in <= 0. {
                    let angle = if self.rng.next() < 0.38 {
                        0.
                    } else {
                        self.rng.side() * self.rng.between([0.17, 0.47])
                    };
                    self.glance(angle);
                }
            }
        }
    }

    pub fn scene(&self, score: &Rig) -> Scene {
        let (a, b) = self.frames(score);
        let t = self.time as f32;
        let frame = if self.motion == Motion::Mind {
            0.
        } else {
            (a as f32 + t * score.fps as f32).min(b as f32)
        };
        let (mut gaze, blink) = self.attention.map(Attention::pose).unwrap_or_default();
        let mut scene = Scene {
            sample: Sample {
                frame,
                ..Sample::default()
            },
            position: self.start,
            heading: self.heading,
            gaze,
            blink,
            objects: self.objects,
            active: self.active,
            mind_active: self.motion == Motion::Mind,
            lift: 0.,
            distance_view: 0.,
            show_objects: (self.rules.paw || self.rules.mind)
                && self.motion != Motion::Sequence
                && !matches!(self.rules.mode, Mode::Quiet | Mode::Static),
        };
        if let Some(path) = &self.route {
            (scene.sample, scene.position, scene.heading) = path.at(score, t);
            scene.distance_view = smooth(t / 1.46) * smooth((path.duration - t) / 1.46);
        }
        if self.contact.is_none() {
            play::avoid(&mut scene, score, self.motion);
        }
        if let (Some(action), Some(index)) = (self.contact, self.active) {
            let start = self.objects.get(index);
            let mind = matches!(action, Action::MindPush | Action::MindPull);
            let push = matches!(action, Action::Push | Action::MindPush);
            let target = play::toss(self.start, self.heading, start, push, mind);
            let end = self.objects.move_to(index, target, None);
            let (at, lift) = play::in_flight(self.start, start, end, t, push, mind);
            scene.objects.set(index, at);
            scene.lift = lift;
            if !mind {
                let offset = rotate(
                    sub(start, play::reach(self.start, self.heading)),
                    -self.heading,
                );
                play::guide(&mut scene.sample, offset, t, !push);
            } else {
                let focus = smooth(t / 0.48) * smooth((2. - t) / 0.48);
                gaze = turn(self.heading, bearing(sub(start, self.start))).clamp(-0.52, 0.52);
                scene.gaze = focus * gaze;
                scene.distance_view = focus * 0.81;
            }
        }
        scene
    }
}
