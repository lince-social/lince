use super::*;
use lince_dynamics::jointed::{BodyDef, Contact, Fixture, HingeDef, Mass, Mode, Rig};
use lince_world::scale::frame::{DQuat, Rel};
use nucleus::canvas::declaration::space::Mount;

const DT: f64 = 1. / 120.;

pub(super) struct Island {
    root: usize,
    members: Vec<usize>,
    rig: Rig,
    last: u64,
    debt: f64,
    remaining: u32,
}

fn shape(name: &str, at: [f64; 3], size: [f64; 3], mode: Mode) -> BodyDef {
    BodyDef {
        source: 0,
        name: name.into(),
        mode,
        at,
        half: size.map(|v| v * 0.5),
        turn: 0.,
        contact: Contact {
            friction: 0.65,
            restitution: 0.28,
        },
        mass: Mass::solid_box(size, 100., "Earth local fixture".into()),
    }
}

impl Island {
    fn new(s: &Space, root: usize) -> Option<Self> {
        let mut bodies = vec![shape(
            "Support",
            [0., 0., -0.08],
            [50., 50., 0.16],
            Mode::Fixed,
        )];
        let mut hinges = vec![];
        let mut spheres = vec![];
        let mut members = vec![root];
        for (index, n) in s
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent == root && n.mount.is_some())
        {
            let id = bodies.len();
            let mode = if n.mount == Some(Mount::Fixed) {
                Mode::Fixed
            } else {
                Mode::Dynamic
            };
            let [x, y, z] = n.position;
            let [width, height, depth] = n.size;
            let at = [x, -z, y];
            let mut body = shape(&n.name, at, [width, depth, height], mode);
            body.source = index as u128 + 1;
            if n.mount == Some(Mount::Hinge) {
                hinges.push(HingeDef {
                    name: n.name.clone(),
                    bodies: [0, id],
                    anchors: [[x - width * 0.5, -z, y + 0.08], [-width * 0.5, 0., 0.]],
                    axis: [0., 0., 1.],
                    limits: Some([-1.5, 1.5]),
                });
            } else if n.mount == Some(Mount::Ball) {
                let r = width * 0.5;
                let m = 4. * std::f64::consts::PI * r * r * r * 60. / 3.;
                body.mass = Mass {
                    kilograms: m,
                    inertia: [0.4 * m * r * r; 3],
                    provenance: "Uniform sphere".into(),
                };
                spheres.push(id);
            }
            members.push(index);
            bodies.push(body);
        }
        let rig = Rig::with_spheres(
            Fixture {
                bodies,
                hinges,
                mates: vec![],
                gravity: [0., 0., -9.81],
                step: DT,
            },
            &spheres,
        )
        .ok()?;
        Some(Self {
            root,
            members,
            rig,
            last: 0,
            debt: 0.,
            remaining: 0,
        })
    }
    fn push(&mut self, id: usize, mode: Mount, d: V) {
        let Some(i) = self.members.iter().position(|p| *p == id) else {
            return;
        };
        let Some(body) = self.rig.state(i) else {
            return;
        };
        let mut point = body.at;
        let def = &self.rig.fixture().bodies[i];
        let mass = def.mass.kilograms;
        let impulse = if mode == Mount::Hinge {
            point[0] += def.half[0] * 0.65;
            [0., -d.z.signum() * mass * 0.85, 0.]
        } else {
            [d.x * mass * 2.2, -d.z * mass * 2.2, mass * 0.45]
        };
        self.rig.impulse(i, impulse, point);
        self.remaining = 480;
        self.last = lince_wire::now_ns();
    }
    fn compatible(&self, before: &Space, after: &Space) -> bool {
        let Some(anchor) = after.nodes.get(self.root) else {
            return false;
        };
        anchor.uid == before.nodes[self.root].uid
            && anchor.mount == Some(Mount::Ground)
            && self.members.iter().skip(1).all(|&i| {
                after.nodes.get(i).is_some_and(|node| {
                    let old = &before.nodes[i];
                    node.uid == old.uid
                        && node.parent == self.root
                        && node.mount == old.mount
                        && node.size == old.size
                        && node.angles == old.angles
                        && node.position == old.position
                })
            })
            && after
                .nodes
                .iter()
                .filter(|n| n.mount.is_some() && n.parent == self.root)
                .count()
                + 1
                == self.members.len()
    }

    fn advance(&mut self) {
        let now = lince_wire::now_ns();
        self.debt += (now.saturating_sub(self.last) as f64 * 1e-9).min(0.08);
        self.last = now;
        while self.debt >= DT && self.remaining > 0 {
            self.debt -= DT;
            self.rig.step();
            self.remaining -= 1;
        }
    }
    fn project(&self, s: &Space, frames: &mut [Rel]) {
        let frame = frames[self.root];
        for (id, &index) in self.members.iter().enumerate().skip(1) {
            if s.nodes[index].mount == Some(Mount::Fixed) {
                continue;
            }
            if let Some(body) = self.rig.state(id) {
                let [x, y, z] = body.at;
                let [a, b, c, d] = body.rotation;
                frames[index] = frame.compose(&Rel {
                    trans: V::new(x, z, -y),
                    rot: DQuat {
                        x: a,
                        y: c,
                        z: -b,
                        w: d,
                    }
                    .normalize(),
                    scale: 1.,
                });
            }
        }
    }
}

fn add(s: &mut Space, at: [f64; 3], form: Form) -> Option<usize> {
    let parent = s.nodes.iter().position(|n| !n.land.is_empty())?;
    let root = s.nodes.len();
    s.nodes.push(Node {
        uid: nucleus::new_uid("r"),
        name: "Earth anchor".into(),
        parent,
        surface: Some(at),
        mount: Some(Mount::Ground),
        ..Default::default()
    });
    if form == Form::Panel && s.records.is_empty() {
        s.records.push(nucleus::canvas::declaration::space::Note {
            uid: nucleus::new_uid("r"),
            title: "Count".into(),
            text: "Earth counter".into(),
            quantity: 0,
        });
    }
    let mut place = |name: &str, form: Form, mount: Mount, position, size, colour| {
        s.nodes.push(Node {
            uid: nucleus::new_uid("r"),
            name: name.into(),
            parent: root,
            mount: Some(mount),
            form,
            position,
            size,
            colour,
            record: (form == Form::Panel).then_some(0),
            ..Default::default()
        })
    };
    match form {
        Form::Frame => {
            place(
                "Rear wall",
                Form::Box,
                Mount::Fixed,
                [0., 1.4, -4.],
                [5., 2.8, 0.16],
                0xa2b1be,
            );
            for sign in [-1., 1.] {
                place(
                    "Side wall",
                    Form::Box,
                    Mount::Fixed,
                    [sign * 2.5, 1.4, -2.],
                    [0.16, 2.8, 4.],
                    0xd6e0e8,
                );
                place(
                    "Facade",
                    Form::Box,
                    Mount::Fixed,
                    [sign * 1.6, 1.4, 0.],
                    [1.8, 2.8, 0.16],
                    0xd6e0e8,
                );
            }
            place(
                "Lintel",
                Form::Box,
                Mount::Fixed,
                [0., 2.57, 0.],
                [1.4, 0.46, 0.16],
                0xb1bfcd,
            );
            place(
                "Hinged door",
                Form::Box,
                Mount::Hinge,
                [0., 1.165, 0.],
                [1.36, 2.27, 0.06],
                0x7869b5,
            );
            place(
                "Loose ball",
                Form::Body,
                Mount::Ball,
                [0.65, 0.22, -2.],
                [0.41; 3],
                0xeb8534,
            );
        }
        Form::Body => place(
            "Loose ball",
            form,
            Mount::Ball,
            [0., 0.23, 0.],
            [0.44; 3],
            0xeb8534,
        ),
        Form::Panel => place(
            "Counter",
            form,
            Mount::Fixed,
            [0., 1.5, 0.],
            [1.2, 0.62, 0.05],
            0x53acb6,
        ),
        _ => place(
            "Fixed box",
            Form::Box,
            Mount::Fixed,
            [0., 0.5, 0.],
            [1.; 3],
            0x59c6ae,
        ),
    }
    Some(root + 1)
}

impl Surface {
    pub(super) fn place_on_earth(self: &Rc<Self>, w: &mut World, form: Form, ray: V) {
        let Some([lat, lon, _]) = self.contact(ray) else {
            w.set(self.message, "Choose a visible point on Earth".into());
            return;
        };
        self.placing.take();
        let mut added = None;
        self.edit(w, |s| added = add(s, [lat, lon, 0.], form));
        if let Some(i) = added
            && i < self.data.borrow().nodes.len()
        {
            self.change(w, |v| v.selected = Some(i));
            w.set(
                self.message,
                "Pinned to Earth · click a ball or hinged door to push it".into(),
            );
        }
    }
    pub(super) fn frames(&self, s: &Space, v: &View) -> Vec<Rel> {
        let mut frames = navigation::camera(s, v);
        for (i, n) in s.nodes.iter().enumerate() {
            if n.mount == Some(Mount::Ground)
                && let Some([lat, lon, _]) = n.surface
            {
                let altitude = self.height(lat, lon);
                frames[i].trans = frames[i].apply(V::Y * altitude);
            } else if n.mount.is_some() {
                frames[i] = frames[n.parent].compose(&Rel {
                    trans: V::from_array(n.position),
                    rot: navigation::angles(n.angles),
                    scale: 1.,
                });
            }
        }
        for island in self.islands.borrow().values() {
            island.project(s, &mut frames);
        }
        frames
    }
    pub(super) fn update_islands(&self, next: &Space) {
        let before = self.data.borrow();
        if before.nodes != next.nodes {
            self.islands
                .borrow_mut()
                .retain(|_, rig| rig.compatible(&before, next));
        }
    }

    pub(super) fn physics(&self, w: &mut World) {
        if w.item_demand(self.item).0 == lince_wire::Lod::Hidden
            || w.peek(self.visiting).flatten().is_some()
        {
            return;
        }
        let mut changed = false;
        let mut awake = false;
        for island in self.islands.borrow_mut().values_mut() {
            if island.remaining > 0 {
                island.advance();
                changed = true;
                awake |= island.remaining > 0;
            }
        }
        if awake {
            w.request_frame(self.item);
        }
        if changed {
            self.refresh(w);
        }
    }

    fn push(&self, w: &mut World, s: &Space, index: usize, frames: &[Rel], ray: V) {
        let n = &s.nodes[index];
        if let Some(mode @ (Mount::Hinge | Mount::Ball)) = n.mount {
            let mut islands = self.islands.borrow_mut();
            let island = match islands.entry(n.parent) {
                std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let Some(rig) = Island::new(s, n.parent) else {
                        return;
                    };
                    slot.insert(rig)
                }
            };
            island.push(index, mode, frames[n.parent].inverse().apply_vector(ray));
            w.request_frame(self.item);
        }
    }

    pub(super) fn pick_on_earth(&self, w: &mut World, v: &View, ray: V) -> Option<usize> {
        let s = self.data.borrow();
        let refs = self.frames(&s, v);
        let (i, d) = s
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.mount.is_some() && n.form != Form::Frame)
            .filter_map(|(i, n)| navigation::hit(n, &refs[i], ray).map(|d| (i, d)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        if let Some([a, b, z]) = self.contact(ray)
            && let Some(g) = ground::Ground::at(&s, v)
            && (g.frame.apply(g.body.site([a, b, z]).trans) - navigation::eye(v)).length() < d
        {
            return None;
        }
        if d < 8. {
            self.push(w, &s, i, &refs, ray);
        }
        Some(i)
    }
}

impl Surface {
    pub(super) fn blocked(&self, w: &mut World, from: &View, to: &View) -> bool {
        if from.travel != Travel::Walk {
            return false;
        }
        let s = self.data.borrow();
        if !s.nodes.iter().any(|n| n.mount.is_some()) {
            return false;
        }
        let frames = self.frames(&s, from);
        let motion = navigation::rotation(from)
            .conjugate()
            .rotate(navigation::eye(to) - navigation::eye(from));
        let dir = motion.normalize_or_zero();
        if dir == V::ZERO {
            return false;
        }
        let Some(g) = ground::Ground::at(&s, from) else {
            return false;
        };
        let up = navigation::rotation(from)
            .conjugate()
            .rotate((navigation::eye(from) - g.frame.trans).normalize_or_zero());
        let mut blocked = false;
        for (i, n) in s
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.mount.is_some() && n.form != Form::Frame)
        {
            let mut f = frames[i];
            if f.trans.length() > V::from_array(n.size).length() + motion.length() + 3. {
                continue;
            }
            for height in [0., 0.8, 1.47] {
                f.trans = frames[i].trans + up * height;
                if navigation::hit(n, &f, dir).is_some_and(|d| d <= motion.length() + 0.2) {
                    self.push(w, &s, i, &frames, dir);
                    blocked = true;
                    break;
                }
            }
        }
        blocked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adding_another_room_and_refining_support_keep_the_first_joint_state() {
        let mut first = super::super::tests::sample();
        let root = add(&mut first, [51.18, -1.82, 0.], Form::Frame).unwrap() - 1;
        let mut island = Island::new(&first, root).unwrap();
        island.push(root + 7, Mount::Hinge, -V::Z);
        for _ in 0..20 {
            island.rig.step();
        }
        let pose = island.rig.state(7);
        let mut next = first.clone();
        add(&mut next, [51.17, -1.82, 0.], Form::Frame).unwrap();
        next.nodes[root].surface = Some([51.18, -1.82, 1.5]);
        assert!(island.compatible(&first, &next));
        assert_eq!(island.rig.state(7), pose);
        next.nodes[root + 7].size[0] *= 2.;
        assert!(!island.compatible(&first, &next));
    }

    #[test]
    fn earth_room_keeps_walls_fixed_while_door_and_ball_move() {
        let mut s = super::super::tests::sample();
        let wall = add(&mut s, [51.18, -1.82, 0.], Form::Frame).unwrap();
        s.validate().unwrap();
        let mut island = Island::new(&s, wall - 1).unwrap();
        let before = island.rig.state(1).unwrap().at;
        let door = wall + 6;
        let ball = door + 1;
        assert_eq!(s.nodes[door].mount, Some(Mount::Hinge));
        assert_eq!(s.nodes[ball].mount, Some(Mount::Ball));
        island.push(door, Mount::Hinge, -V::Z);
        island.push(ball, Mount::Ball, -V::X);
        for _ in 0..35 {
            island.rig.step();
        }
        assert_eq!(before, island.rig.state(1).unwrap().at);
        assert!(island.rig.state(7).unwrap().rotation[2].abs() > 0.01);
        assert!(island.rig.state(8).unwrap().at[0] < 0.5);
        island.rig.reset();
        assert!(island.rig.state(7).unwrap().rotation[2].abs() < 1e-6);
    }
}
