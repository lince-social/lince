//! Content used from inside the room (Workspace stage 024; 05.T07, D07.9, D03.3).
//!
//! A [`Panel`] is a presentation mounted on a face of the room: content of `half` item units each
//! side of its centre (item space: top-left origin, as every face of the Stage), `scale` world
//! units an item unit, its front along its pose's Z, standing on a face chart (stage 022's
//! [`Chart`]) a little off the face. [`Contents`] holds the room's panels, one list shared by every
//! view (D03.3: one instance buffer), and keeps per view what each panel is there ([`Seen`]):
//!
//! - **Off screen**: outside the view's frustum, or seen from behind (panels are one-sided).
//! - **Occluded**: in view, but the room's static geometry hides every sampled point of it (its
//!   centre and four corners inset by a tenth, one ray each through the room's colliders).
//! - **Marker**: in view and not hidden, but its projected density, logical px an item unit at
//!   its centre's depth, is below the panel's declared readable density: a bounded marker stands
//!   for it.
//! - **Readable**: its content is drawn and takes the pointer.
//!
//! **Input.** A pointer is projected from the view's camera through the device point, exactly as
//! the Stage's spatial picking does (`pick::ray`, `pick::face_hit`, a nearer collider hiding the
//! face): on a readable panel it is the content's ([`Target::Content`], in item space), on a
//! marker it only names the presentation ([`Target::Marker`]), elsewhere it is navigation's. A
//! press on readable content gives that panel the keys; while it holds them text goes to it and
//! the navigator gets no input ([`Contents::camera_input`]). Escape, a press anywhere else, or the
//! panel ceasing to be readable in the input view (view 0) gives the keys back to navigation.
//!
//! **Budget (D07.9).** Each frame a panel readable in some view gets a frame callback when its
//! content wants one (it is animated, or input damaged it); one that is readable nowhere —
//! occluded, beyond its readable density or off screen in every view — has its callback
//! withheld, so its program draws nothing and costs no Content work; its damage waits until it
//! is readable again. Mips are built only after a frame was drawn (damage). The buffer scale
//! asked of the content follows the largest projected device density among the views it is
//! readable in, in eighths of an octave between 1/8 and 8, and is asked again only when it
//! changes. A popup stays on its panel's texture ([`Contents::popup`]).
//!
//! Cost: per view and panel one plane test and a sphere test, and for a panel in view up to five
//! rays; per pointer one plane test a panel and one ray. No content is touched for a panel that is
//! not readable.
//!
//! The fixture: [`panels`] on the walls of `room::doorway_room`, [`partition`], [`eye`].

use super::Room;
use crate::geom::IRect;
use crate::input::camera3d::CameraInput;
use crate::stage::spatial::pick::{face_hit, ray};
use lince_scene::doc::surface::Chart;
use lince_wire::{Lod, Pose};
use lince_world::camera::Camera;
use lince_world::collide::{Colliders, Obb};
use lince_world::math::{DVec3, Quat, Vec3};

/// A face hides behind geometry only nearer by more than this share of its distance plus a
/// hundredth of a unit (the Stage's picking tolerance).
const COPLANAR: f64 = 1e-4;
/// The most characters the fixture content keeps.
const TYPED_MAX: usize = 256;
/// The buffer scale's range, eighths of an octave (1/8 to 8).
const SCALE_Q: f64 = 24.0;

/// The status after Escape gave the keys back.
pub const RELEASED: &str = "Navigation has the keys again.";
/// The status after a press on a marker.
pub const TOO_FAR: &str = "Too far to use: come closer to read it.";
/// The status after the focused panel stopped being readable.
pub const OUT_OF_REACH: &str = "The panel is out of reach: navigation has the keys again.";

/// What a panel is in one view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reach {
    /// Outside the view, or seen from behind.
    #[default]
    OffScreen,
    /// In view, every sampled point hidden by the room.
    Occluded,
    /// In view and unhidden, below its readable density: a marker stands for it.
    Marker,
    /// Its content is drawn and takes the pointer.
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

    /// The Stage's level of detail for it.
    pub fn lod(self) -> Lod {
        match self {
            Reach::OffScreen | Reach::Occluded => Lod::Hidden,
            Reach::Marker => Lod::Proxy,
            Reach::Readable => Lod::Live,
        }
    }
}

/// A panel in one view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub reach: Reach,
    /// Logical px an item unit at its centre's depth; 0 when off screen.
    pub density: f32,
    /// Units from the camera to its centre.
    pub distance: f64,
    /// The buffer scale this view's device density asks, in eighths of an octave: `2^(q/8)`.
    pub scale_q: i8,
}

/// One view of the room: its camera, its target in device px and its device px a logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub camera: Camera,
    pub target: IRect,
    pub px_per_logical: f32,
}

impl Eye {
    /// The device point a world point projects to; `None` behind the near plane.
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

/// A presentation mounted on a face of the room.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// The presentation's identity, the same in every view.
    pub id: u64,
    /// The Record its content shows.
    pub content: u64,
    pub name: String,
    /// Its centre, rotation (front along Z, item x along X, item y along Y) and world units an
    /// item unit.
    pub pose: Pose,
    /// Item units each side of the centre.
    pub half: [f32; 2],
    /// The least logical px an item unit at which it reads.
    pub readable: f32,
    /// Its control's rectangle, item space: x0, y0, x1, y1.
    pub control: [f32; 4],
    /// Its content asks for a frame on every frame (a clock).
    pub animated: bool,
}

impl Panel {
    fn rot(&self) -> Quat {
        Quat::from_array(self.pose.rot).normalize()
    }

    /// The world position of its centre, units.
    pub fn centre(&self) -> DVec3 {
        DVec3::new(self.pose.pos[0], self.pose.pos[1], self.pose.pos[2])
    }

    /// Its front's direction.
    pub fn normal(&self) -> DVec3 {
        self.rot().rotate(Vec3::Z).as_dvec3()
    }

    /// The radius of its bounding sphere, units.
    pub fn radius(&self) -> f64 {
        f64::from(self.half[0].hypot(self.half[1]) * self.pose.scale)
    }

    /// The world point of item-space point `local`.
    pub fn point(&self, local: [f32; 2]) -> DVec3 {
        let q = self.rot();
        let s = f64::from(self.pose.scale);
        self.centre()
            + q.rotate(Vec3::X).as_dvec3() * (f64::from(local[0] - self.half[0]) * s)
            + q.rotate(Vec3::Y).as_dvec3() * (f64::from(local[1] - self.half[1]) * s)
    }

    /// The centre of its control, item space.
    pub fn control_centre(&self) -> [f32; 2] {
        let c = self.control;
        [(c[0] + c[2]) * 0.5, (c[1] + c[3]) * 0.5]
    }

    /// The points whose sight decides whether it is hidden: its centre and four corners inset by
    /// a tenth, item space.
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

/// The pose of a panel on a face: `at` along the chart's axes from its origin, `offset` units off
/// the face along its normal, its front along the normal, item x along `u` and item y along `v`.
/// The chart's lengths are world units.
pub fn pose_on(chart: &Chart, at: [f64; 2], offset: f64, scale: f32) -> Pose {
    let p = chart.point(at, offset);
    let r = chart.rotation();
    Pose {
        pos: p,
        rot: [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32],
        scale,
    }
}

/// What a frame, a pointer or a press found under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// A readable panel's content, at `local` in item space.
    Content { panel: u64, local: [f32; 2] },
    /// A panel shown as a marker: it is named, its content takes nothing.
    Marker { panel: u64 },
    /// No content: the pointer is navigation's.
    Navigation,
}

/// A key the router is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Text(char),
    /// Gives the keys back to navigation; it goes no further.
    Escape,
}

/// Where a key went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    Content(u64),
    Navigation,
}

/// A panel's frame callbacks and the work they cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Frame callbacks sent: each is one frame its content draws.
    pub callbacks: u64,
    /// Mip chains built, each after a drawn frame.
    pub mips: u64,
    /// Frames on which it wanted a frame and the callback was withheld.
    pub withheld: u64,
    /// Buffer scales asked of its content.
    pub scale_asks: u64,
    /// The buffer scale last asked, eighths of an octave.
    pub scale_q: Option<i8>,
}

/// One frame of the room's content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Survey {
    /// Panels by what they are in the view that shows them best.
    pub readable: usize,
    pub markers: usize,
    pub occluded: usize,
    pub off_screen: usize,
    /// Frame callbacks sent and withheld.
    pub callbacks: usize,
    pub withheld: usize,
    /// Rays cast to decide occlusion.
    pub rays: usize,
}

/// The fixture content behind a panel and its budget.
#[derive(Clone, Debug, Default)]
struct State {
    work: Work,
    damaged: bool,
    typed: String,
    uses: u32,
}

/// The room's mounted content: its panels (one list for every view), what each is in each view,
/// who has the keys, and what each panel's content was asked to do.
#[derive(Clone, Debug, Default)]
pub struct Contents {
    panels: Vec<Panel>,
    state: Vec<State>,
    seen: Vec<Vec<Seen>>,
    focus: Option<u64>,
    status: Option<&'static str>,
}

impl Contents {
    /// The panels, none seen yet, navigation holding the keys.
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

    /// The panels as view `view` saw them in the last frame, in the panels' order.
    pub fn seen(&self, view: usize) -> &[Seen] {
        self.seen.get(view).map_or(&[], Vec::as_slice)
    }

    /// What panel `id` was in view `view` in the last frame.
    pub fn reach(&self, view: usize, id: u64) -> Option<Reach> {
        let i = self.index(id)?;
        self.seen.get(view)?.get(i).map(|s| s.reach)
    }

    /// The panel holding the keys; `None`: navigation holds them.
    pub fn focus(&self) -> Option<u64> {
        self.focus
    }

    /// Why the keys last went back to navigation, or why a press took nothing.
    pub fn status(&self) -> Option<&'static str> {
        self.status
    }

    pub fn work(&self, id: u64) -> Option<Work> {
        self.index(id).map(|i| self.state[i].work)
    }

    /// What was typed into panel `id`'s content.
    pub fn typed(&self, id: u64) -> Option<&str> {
        self.index(id).map(|i| self.state[i].typed.as_str())
    }

    /// How often panel `id`'s control was used.
    pub fn uses(&self, id: u64) -> Option<u32> {
        self.index(id).map(|i| self.state[i].uses)
    }

    /// One frame: what each panel is in each of `eyes` (the first is the input view), the keys
    /// back to navigation if their panel stopped being readable there, then each panel's frame
    /// callback sent or withheld and its buffer scale.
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
            // What it is in the view that shows it best, and the largest scale a view it reads
            // in asks.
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

    /// What the pointer at device point `pos` of `eye` meets: the nearest panel along its ray,
    /// unless the room is nearer; that panel's content when it is readable, its marker when it is
    /// one; else navigation.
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

    /// A press at device point `pos` of `eye`: on readable content its panel takes the keys (and
    /// its control is used when the press is on it); anywhere else navigation takes them.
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

    /// A key: to the panel holding the keys, else to navigation. Escape gives them back.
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

    /// What of `input` reaches the navigator: all of it while navigation holds the keys, nothing
    /// while a panel holds them.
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

    /// Where a popup of `size` item units that panel `id`'s content asks at `at` goes: moved onto
    /// the panel, and cut to it when larger, as x0, y0, x1, y1 in item space. A popup never
    /// leaves its panel's texture.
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

/// What `p` is in `eye`, and the rays cast to decide it.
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

/// Whether nothing of `c` lies between `from` and `to`.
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

/// The panel on the dividing wall, facing the first room.
pub const WALL_PANEL: u64 = 11;
/// The panel on the second room's north wall, facing the doorway.
pub const NORTH_PANEL: u64 = 12;
/// Where the walk towards the wall panel starts: in the first room in front of it, at eye
/// height, units (the panel is 4.8 m away and reads as a marker).
pub const FAR_SPOT: DVec3 = DVec3::new(230.0, -400.0, 160.0);
/// The camera's heading at [`FAR_SPOT`]: towards the dividing wall (+y).
pub const FAR_YAW: f32 = std::f32::consts::PI;
/// Within this many units of the wall panel's centre it is readable from the walker's eye
/// (0.1 units an item unit, readable from 0.6 px an item unit: about 1.65 m in [`eye`]).
pub const NEAR: f64 = 130.0;
/// Beyond this many units it is a marker again.
pub const AWAY: f64 = 300.0;
/// A camera in the second room, units: the north panel is in plain sight.
pub const SECOND_ROOM: DVec3 = DVec3::new(0.0, 250.0, 160.0);

/// The chart of a wall face looking towards −y whose top-left corner, seen from the front, is
/// at `corner` (units): `u` along −x, `v` down.
fn south_facing(corner: DVec3) -> Chart {
    Chart {
        origin: [corner.x, corner.y, corner.z],
        u: [-1.0, 0.0, 0.0],
        v: [0.0, 0.0, -1.0],
    }
}

/// The room's two panels: a 40 × 30 cm clock with a control on the dividing wall's face towards
/// the first room (centre 2.3 m east, 1.4 m up, 1 cm off the face), and a 2 × 1.5 m screen on the
/// second room's north wall (2.5 m east, 1.4 m up), behind the dividing wall from the first room.
/// Both are animated: they want a frame on every frame.
pub fn panels() -> Vec<Panel> {
    // The dividing wall's face towards the first room is y = 0.85 m; the north wall's inner face
    // y = 5.7 m; both 4 m east and 2.6 m up at their top-left corner.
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

/// A partition, 0.8 × 0.05 × 0.8 m, carried between [`FAR_SPOT`]'s line and the wall panel 0.64 m
/// before it.
pub fn partition() -> Obb {
    Obb {
        centre: DVec3::new(230.0, 20.0, 150.0),
        rot: Quat::IDENTITY,
        half: Vec3::new(40.0, 2.5, 40.0),
    }
}

/// The fixture's view of `camera`: 1620 × 1080 device px, one a logical px.
pub fn eye(camera: Camera) -> Eye {
    Eye {
        camera,
        target: IRect::from_size(1620, 1080),
        px_per_logical: 1.0,
    }
}
