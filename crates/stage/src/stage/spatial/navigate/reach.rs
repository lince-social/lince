use super::Room;
use crate::geom::IRect;
use crate::input::camera3d::CameraInput;
use crate::stage::spatial::pick::{face_hit, ray};
use lince_scene::doc::surface::Chart;
use lince_wire::{Lod, Pose};
use lince_world::camera::Camera;
use lince_world::collide::{Colliders, Obb};
use lince_world::math::{DVec3, Quat, Vec3};

const COPLANAR: f64 = 1e-4;
const TYPED_MAX: usize = 256;
const SCALE_Q: f64 = 24.0;

pub const RELEASED: &str = "Navigation has the keys again.";
pub const TOO_FAR: &str = "Too far to use: come closer to read it.";
pub const OUT_OF_REACH: &str = "The panel is out of reach: navigation has the keys again.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reach {
    #[default]
    OffScreen,
    Occluded,
    Marker,
    Readable,
}

impl Reach {
    pub fn name(self) -> &'static str {
        match self {
            Reach::OffScreen => "off screen",
            Reach::Occluded => "occluded",
            Reach::Marker => "a marker",
            Reach::Readable => "readable",
        }
    }

    pub fn lod(self) -> Lod {
        match self {
            Reach::OffScreen | Reach::Occluded => Lod::Hidden,
            Reach::Marker => Lod::Proxy,
            Reach::Readable => Lod::Live,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub reach: Reach,
    pub density: f32,
    pub distance: f64,
    pub scale_q: i8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub camera: Camera,
    pub target: IRect,
    pub px_per_logical: f32,
}

impl Eye {
    pub fn screen(&self, p: DVec3) -> Option<[f64; 2]> {
        let ndc = self.camera.project((p - self.camera.pos).as_vec3())?;
        let w = f64::from(self.target.width().max(1));
        let h = f64::from(self.target.height().max(1));
        Some([
            f64::from(self.target.x0) + (f64::from(ndc[0]) + 1.0) * 0.5 * w,
            f64::from(self.target.y0) + (f64::from(ndc[1]) + 1.0) * 0.5 * h,
        ])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub id: u64,
    pub content: u64,
    pub name: String,
    pub pose: Pose,
    pub half: [f32; 2],
    pub readable: f32,
    pub control: [f32; 4],
    pub animated: bool,
}

impl Panel {
    fn rot(&self) -> Quat {
        Quat::from_array(self.pose.rot).normalize()
    }

    pub fn centre(&self) -> DVec3 {
        DVec3::new(self.pose.pos[0], self.pose.pos[1], self.pose.pos[2])
    }

    pub fn normal(&self) -> DVec3 {
        self.rot().rotate(Vec3::Z).as_dvec3()
    }

    pub fn radius(&self) -> f64 {
        f64::from(self.half[0].hypot(self.half[1]) * self.pose.scale)
    }

    pub fn point(&self, local: [f32; 2]) -> DVec3 {
        let q = self.rot();
        let s = f64::from(self.pose.scale);
        self.centre()
            + q.rotate(Vec3::X).as_dvec3() * (f64::from(local[0] - self.half[0]) * s)
            + q.rotate(Vec3::Y).as_dvec3() * (f64::from(local[1] - self.half[1]) * s)
    }

    pub fn control_centre(&self) -> [f32; 2] {
        let c = self.control;
        [(c[0] + c[2]) * 0.5, (c[1] + c[3]) * 0.5]
    }

    fn samples(&self) -> [[f32; 2]; 5] {
        let [w, h] = self.half;
        [
            [w, h],
            [0.2 * w, 0.2 * h],
            [1.8 * w, 0.2 * h],
            [0.2 * w, 1.8 * h],
            [1.8 * w, 1.8 * h],
        ]
    }
}

pub fn pose_on(chart: &Chart, at: [f64; 2], offset: f64, scale: f32) -> Pose {
    let p = chart.point(at, offset);
    let r = chart.rotation();
    Pose {
        pos: p,
        rot: [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32],
        scale,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Content { panel: u64, local: [f32; 2] },
    Marker { panel: u64 },
    Navigation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Text(char),
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    Content(u64),
    Navigation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub callbacks: u64,
    pub mips: u64,
    pub withheld: u64,
    pub scale_asks: u64,
    pub scale_q: Option<i8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Survey {
    pub readable: usize,
    pub markers: usize,
    pub occluded: usize,
    pub off_screen: usize,
    pub callbacks: usize,
    pub withheld: usize,
    pub rays: usize,
}

#[derive(Clone, Debug, Default)]
struct State {
    work: Work,
    damaged: bool,
    typed: String,
    uses: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Contents {
    panels: Vec<Panel>,
    state: Vec<State>,
    seen: Vec<Vec<Seen>>,
    focus: Option<u64>,
    status: Option<&'static str>,
}

impl Contents {
    pub fn new(panels: Vec<Panel>) -> Contents {
        let state = vec![State::default(); panels.len()];
        Contents {
            panels,
            state,
            seen: Vec::new(),
            focus: None,
            status: None,
        }
    }

    pub fn panels(&self) -> &[Panel] {
        &self.panels
    }

    pub fn panel(&self, id: u64) -> Option<&Panel> {
        self.panels.iter().find(|p| p.id == id)
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.panels.iter().position(|p| p.id == id)
    }

    pub fn seen(&self, view: usize) -> &[Seen] {
        self.seen.get(view).map_or(&[], Vec::as_slice)
    }

    pub fn reach(&self, view: usize, id: u64) -> Option<Reach> {
        let i = self.index(id)?;
        self.seen.get(view)?.get(i).map(|s| s.reach)
    }

    pub fn focus(&self) -> Option<u64> {
        self.focus
    }

    pub fn status(&self) -> Option<&'static str> {
        self.status
    }

    pub fn work(&self, id: u64) -> Option<Work> {
        self.index(id).map(|i| self.state[i].work)
    }

    pub fn typed(&self, id: u64) -> Option<&str> {
        self.index(id).map(|i| self.state[i].typed.as_str())
    }

    pub fn uses(&self, id: u64) -> Option<u32> {
        self.index(id).map(|i| self.state[i].uses)
    }

    pub fn frame(&mut self, room: &Room, eyes: &[Eye]) -> Survey {
        let mut survey = Survey::default();
        let mut seen = Vec::with_capacity(eyes.len());
        for e in eyes {
            let mut row = Vec::with_capacity(self.panels.len());
            for p in &self.panels {
                let (s, rays) = see(room, e, p);
                survey.rays = survey.rays.saturating_add(rays);
                row.push(s);
            }
            seen.push(row);
        }
        self.seen = seen;
        if let Some(id) = self.focus
            && self.reach(0, id) != Some(Reach::Readable)
        {
            self.focus = None;
            self.status = Some(OUT_OF_REACH);
        }
        for (i, (p, st)) in self.panels.iter().zip(&mut self.state).enumerate() {
            let mut best = Reach::OffScreen;
            let mut asked: Option<i8> = None;
            for s in self.seen.iter().filter_map(|row| row.get(i)) {
                best = best.max(s.reach);
                if s.reach == Reach::Readable {
                    asked = Some(asked.map_or(s.scale_q, |q| q.max(s.scale_q)));
                }
            }
            let count = match best {
                Reach::OffScreen => &mut survey.off_screen,
                Reach::Occluded => &mut survey.occluded,
                Reach::Marker => &mut survey.markers,
                Reach::Readable => &mut survey.readable,
            };
            *count = count.saturating_add(1);
            let wants = p.animated || st.damaged;
            let w = &mut st.work;
            if let Some(q) = asked {
                if w.scale_q != Some(q) {
                    w.scale_q = Some(q);
                    w.scale_asks = w.scale_asks.saturating_add(1);
                }
                if wants {
                    w.callbacks = w.callbacks.saturating_add(1);
                    w.mips = w.mips.saturating_add(1);
                    st.damaged = false;
                    survey.callbacks = survey.callbacks.saturating_add(1);
                }
            } else if wants {
                w.withheld = w.withheld.saturating_add(1);
                survey.withheld = survey.withheld.saturating_add(1);
            }
        }
        survey
    }

    pub fn pointer(&self, room: &Room, eye: &Eye, pos: [f64; 2]) -> Target {
        let (origin, dir) = ray(&eye.camera, eye.target, pos);
        let nearest = self
            .panels
            .iter()
            .filter_map(|p| {
                face_hit(origin, dir, &p.pose, [p.half[0], p.half[1], 0.0]).map(|(t, l)| (t, p, l))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((t, p, local)) = nearest else {
            return Target::Navigation;
        };
        let reach = t * (1.0 + COPLANAR) + 1.0;
        if room
            .colliders
            .ray(origin, dir, reach)
            .is_some_and(|b| b < t * (1.0 - COPLANAR) - 0.01)
        {
            return Target::Navigation;
        }
        match see(room, eye, p).0.reach {
            Reach::Readable => Target::Content { panel: p.id, local },
            Reach::Marker => Target::Marker { panel: p.id },
            Reach::OffScreen | Reach::Occluded => Target::Navigation,
        }
    }

    pub fn press(&mut self, room: &Room, eye: &Eye, pos: [f64; 2]) -> Target {
        let target = self.pointer(room, eye, pos);
        match target {
            Target::Content { panel, local } => {
                if let Some(i) = self.index(panel) {
                    let c = self.panels[i].control;
                    let st = &mut self.state[i];
                    st.damaged = true;
                    if (c[0]..=c[2]).contains(&local[0]) && (c[1]..=c[3]).contains(&local[1]) {
                        st.uses = st.uses.saturating_add(1);
                    }
                }
                self.focus = Some(panel);
                self.status = None;
            }
            Target::Marker { .. } => {
                self.focus = None;
                self.status = Some(TOO_FAR);
            }
            Target::Navigation => {
                self.focus = None;
                self.status = None;
            }
        }
        target
    }

    pub fn key(&mut self, key: Key) -> Routed {
        let Some(id) = self.focus else {
            return Routed::Navigation;
        };
        match key {
            Key::Escape => {
                self.focus = None;
                self.status = Some(RELEASED);
                Routed::Navigation
            }
            Key::Text(c) => {
                if let Some(i) = self.index(id) {
                    let st = &mut self.state[i];
                    if st.typed.chars().count() < TYPED_MAX {
                        st.typed.push(c);
                    }
                    st.damaged = true;
                }
                Routed::Content(id)
            }
        }
    }

    pub fn camera_input(&self, input: &CameraInput) -> CameraInput {
        if self.focus.is_some() {
            CameraInput {
                since: input.since,
                ..CameraInput::default()
            }
        } else {
            *input
        }
    }

    pub fn popup(&self, id: u64, at: [f32; 2], size: [f32; 2]) -> Option<[f32; 4]> {
        let p = self.panel(id)?;
        let (wide, high) = (2.0 * p.half[0].max(0.0), 2.0 * p.half[1].max(0.0));
        let w = size[0].max(0.0).min(wide);
        let h = size[1].max(0.0).min(high);
        let x = at[0].max(0.0).min(wide - w);
        let y = at[1].max(0.0).min(high - h);
        Some([x, y, x + w, y + h])
    }
}

fn see(room: &Room, eye: &Eye, p: &Panel) -> (Seen, usize) {
    let cam = &eye.camera;
    let centre = p.centre();
    let rel = centre - cam.pos;
    let distance = rel.length();
    let off = Seen {
        distance,
        ..Seen::default()
    };
    if !distance.is_finite() || (cam.pos - centre).dot(p.normal()) <= 0.0 {
        return (off, 0);
    }
    if !cam.frustum().sphere(rel.as_vec3(), p.radius() as f32) {
        return (off, 0);
    }
    let depth = rel
        .dot(cam.forward().as_dvec3())
        .max(f64::from(cam.near).max(1.0));
    let focal = f64::from(cam.focal_px(eye.target.height().max(1) as f32));
    let device = f64::from(p.pose.scale) * focal / depth;
    let density = (device / f64::from(eye.px_per_logical.max(1e-3))) as f32;
    let scale_q = (8.0 * device.max(1e-9).log2())
        .round()
        .clamp(-SCALE_Q, SCALE_Q) as i8;
    let mut rays = 0usize;
    let mut open = false;
    for local in p.samples() {
        rays = rays.saturating_add(1);
        if clear(&room.colliders, cam.pos, p.point(local)) {
            open = true;
            break;
        }
    }
    let reach = if !open {
        Reach::Occluded
    } else if density >= p.readable {
        Reach::Readable
    } else {
        Reach::Marker
    };
    (
        Seen {
            reach,
            density,
            distance,
            scale_q,
        },
        rays,
    )
}

fn clear(c: &Colliders, from: DVec3, to: DVec3) -> bool {
    let d = to - from;
    let len = d.length();
    if len.is_nan() || len <= 1e-9 {
        return true;
    }
    let dir = (d * (1.0 / len)).as_vec3();
    c.ray(from, dir, len)
        .is_none_or(|t| t >= len * (1.0 - COPLANAR) - 0.01)
}

pub const WALL_PANEL: u64 = 11;
pub const NORTH_PANEL: u64 = 12;
pub const FAR_SPOT: DVec3 = DVec3::new(230.0, -400.0, 160.0);
pub const FAR_YAW: f32 = std::f32::consts::PI;
pub const NEAR: f64 = 130.0;
pub const AWAY: f64 = 300.0;
pub const SECOND_ROOM: DVec3 = DVec3::new(0.0, 250.0, 160.0);

fn south_facing(corner: DVec3) -> Chart {
    Chart {
        origin: [corner.x, corner.y, corner.z],
        u: [-1.0, 0.0, 0.0],
        v: [0.0, 0.0, -1.0],
    }
}

pub fn panels() -> Vec<Panel> {
    let wall = south_facing(DVec3::new(400.0, 85.0, 260.0));
    let north = south_facing(DVec3::new(400.0, 570.0, 260.0));
    vec![
        Panel {
            id: WALL_PANEL,
            content: 101,
            name: "Wall panel".to_owned(),
            pose: pose_on(&wall, [170.0, 120.0], 1.0, 0.1),
            half: [200.0, 150.0],
            readable: 0.6,
            control: [40.0, 200.0, 160.0, 260.0],
            animated: true,
        },
        Panel {
            id: NORTH_PANEL,
            content: 102,
            name: "North panel".to_owned(),
            pose: pose_on(&north, [150.0, 120.0], 1.0, 0.5),
            half: [200.0, 150.0],
            readable: 0.6,
            control: [40.0, 200.0, 160.0, 260.0],
            animated: true,
        },
    ]
}

pub fn partition() -> Obb {
    Obb {
        centre: DVec3::new(230.0, 20.0, 150.0),
        rot: Quat::IDENTITY,
        half: Vec3::new(40.0, 2.5, 40.0),
    }
}

pub fn eye(camera: Camera) -> Eye {
    Eye {
        camera,
        target: IRect::from_size(1620, 1080),
        px_per_logical: 1.0,
    }
}
