use super::*;
use crate::workspace::Feed;
use lince_map::Coordinate;

pub(in crate::workspace::space) struct Window {
    pub faces: Vec<([V; 3], u32)>,
    eye: V,
    width: f64,
    height: f64,
    radius: f64,
}

impl Window {
    fn project(&self, p: V) -> V {
        let t = self.eye.z / (self.eye.z - p.z);
        let depth = self.eye.z.min(0.035) * (0.04 + t * 0.8);
        self.eye.lerp(p, (self.eye.z - depth) / (self.eye.z - p.z))
    }

    fn side(&self, plane: usize, p: V) -> f64 {
        let e = self.eye;
        let x = e.z * p.x - e.x * p.z;
        let y = e.z * p.y - e.y * p.z;
        match plane {
            0 => -p.z,
            1 => self.width * (e.z - p.z) * 0.5 + x,
            2 => self.width * (e.z - p.z) * 0.5 - x,
            3 => y,
            _ => self.height * (e.z - p.z) - y,
        }
    }

    fn face(&mut self, points: [V; 4], colour: u32) {
        if self.faces.len() >= 3000 || points.iter().any(|p| p.length() > self.radius) {
            return;
        }
        let mut current = [V::ZERO; 16];
        current[..4].copy_from_slice(&points);
        let mut count = 4;
        for plane in 0..5 {
            let mut out = [V::ZERO; 16];
            let mut n = 0;
            let mut a = current[count - 1];
            let mut da = self.side(plane, a);
            for &b in &current[..count] {
                let db = self.side(plane, b);
                if n + 2 > out.len() {
                    return;
                }
                if (da < 0.) != (db < 0.) {
                    out[n] = a.lerp(b, da / (da - db));
                    n += 1;
                }
                if db >= 0. {
                    out[n] = b;
                    n += 1;
                }
                da = db;
                a = b;
            }
            if n < 3 {
                return;
            }
            current = out;
            count = n;
        }
        let a = self.project(current[0]);
        for i in 2..count {
            self.faces.push((
                [a, self.project(current[i - 1]), self.project(current[i])],
                colour,
            ));
        }
    }

    fn solid(&mut self, n: &Node, f: Rel) {
        let half = V::from_array(n.size) * 0.5;
        let corners: [V; 8] = std::array::from_fn(|i| {
            let side = |k: usize| if i & (1usize << k) == 0 { -1. } else { 1. };
            f.apply(half.mul_elem(V::new(side(0), side(1), side(2))))
        });
        let shade = |level: u32| {
            let [_, r, g, b] = n.colour.to_be_bytes();
            let [r, g, b] = [r, g, b].map(|c| (u32::from(c) * level / 100) as u8);
            u32::from_be_bytes([0, r, g, b])
        };
        if n.form == Form::Body {
            let tips = [V::X, V::Z, -V::X, -V::Z].map(|p| f.apply(p.mul_elem(half)));
            for i in 0..4 {
                for side in [1., -1.] {
                    let pole = f.apply(V::Y * (half.y * side));
                    self.face(
                        [pole, tips[i], tips[(i + 1) % 4], pole],
                        shade(if side > 0. { 100 } else { 72 }),
                    );
                }
            }
            return;
        }
        for (indices, light) in [
            ([0, 2, 6, 4], 72),
            ([1, 3, 7, 5], 72),
            ([0, 1, 5, 4], 60),
            ([2, 3, 7, 6], 100),
            ([0, 1, 3, 2], 88),
            ([4, 5, 7, 6], 88),
        ] {
            self.face(indices.map(|i| corners[i]), shade(light));
        }
    }
}

#[derive(Default)]
pub(super) struct Budget {
    openings: u8,
    fraction: f64,
}

impl Budget {
    pub(super) fn admit(&mut self, area: f64) -> Option<usize> {
        if self.openings == 4 || !area.is_finite() || area <= 0. {
            return None;
        }
        let available = (0.25 - self.fraction).max(0.);
        let cost = area.min(available);
        self.openings += 1;
        self.fraction += cost;
        Some((32. * cost.sqrt()).ceil().clamp(3., 16.) as usize)
    }
}

pub(super) fn preview(
    child: &Surface,
    source: Pid,
    e: &Entrance,
    eye: V,
    (world, feed): (&World, &Feed),
    steps: usize,
    budget: &mut Budget,
) -> Option<Window> {
    let scene = child.data.try_borrow().ok()?;
    let i = scene.nodes.iter().position(|n| !n.land.is_empty())?;
    let body = Ellipsoid(V::from_array(scene.nodes[i].size) * 0.5);
    let [lat, lon, h] = e.arrival;
    if eye.z < 0.002 || lat.abs() > 90. || lon.abs() > 180. {
        return None;
    }
    let origin = body
        .site([lat, lon, child.height(lat, lon) + (h - 1.68).max(0.)])
        .compose(&Rel {
            rot: navigation::angles([0., e.exit_heading, 0.]),
            ..Rel::IDENTITY
        });
    let mut view = child.camera.borrow().clone();
    view.node = i;
    navigation::set_rotation(&mut view, origin.rot);
    view.offset = origin.apply(-V::Z * view.distance).to_array();
    let frames = child.frames(&scene, &view);
    let mut window = Window {
        eye,
        width: e.width,
        height: e.height,
        radius: e.radius,
        faces: Vec::new(),
    };
    let map = child.earth.borrow();
    let field = child.terrain.borrow();
    let floor = |x: f64, z: f64| {
        let [lat, lon, _] = body.geographic(origin.apply(V::new(x, 0., z)));
        let at = Coordinate {
            latitude: lat,
            longitude: lon,
        };
        let y = map.height(&scene, &field, lat, lon);
        (
            origin.inverse().apply(body.site([lat, lon, y]).trans),
            map.sample_colour(&scene.globe, at),
        )
    };
    let mut row = Vec::new();
    for j in 0..=steps {
        let d = (j as f64 / steps as f64).powi(3) * e.radius * 0.99;
        let span = (0.5 * e.width + d * (eye.x.abs() + e.width * 0.5) / eye.z).min(e.radius);
        let mut next = Vec::with_capacity(2 * steps + 1);
        for p in 0..=2 * steps {
            let (point, c) = floor((p as f64 / steps as f64 - 1.) * span, -d);
            if p > 0 && j > 0 {
                window.face([row[p - 1], row[p], point, next[p - 1]], c);
            }
            next.push(point);
        }
        row = next;
    }
    for (node, f) in scene
        .nodes
        .iter()
        .zip(&frames)
        .filter(|(n, f)| n.mount.is_some() && n.form != Form::Frame && f.trans.length() <= e.radius)
        .take(64)
    {
        window.solid(node, *f);
    }
    if e.depth == 2 {
        for link in scene
            .globe
            .entrances
            .iter()
            .filter(|d| d.organ.is_empty() && d.depth > 0)
            .take(4)
        {
            let Some(ws) = feed.workspaces.iter().find(|ws| {
                ws.pid != child.pid && ws.pid != source && local(ws, link, !child.temporary.get())
            }) else {
                continue;
            };
            let site = origin.inverse().compose(&child.site(link, body));
            let viewer = site.inverse().apply(eye);
            if viewer.z <= 0. || viewer.length() > link.reveal || site.trans.length() > e.radius {
                continue;
            }
            let area = link.width * link.height / viewer.length_squared().max(0.001);
            let Some(count) = budget.admit(area) else {
                break;
            };
            let quad = |x: f64, y: f64, w: f64, h: f64, z: f64| {
                [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]
                    .map(|[a, b]| site.apply(V::new(x + a * w * 0.5, y + b * h * 0.5, z)))
            };
            window.face(
                quad(0., link.height * 0.5, link.width, link.height, 0.),
                0x203349,
            );
            if let Some(grandchild) = host(world, ws.pid) {
                let mut final_link = link.clone();
                final_link.depth = 1;
                if let Some(nested) = preview(
                    &grandchild,
                    child.pid,
                    &final_link,
                    viewer,
                    (world, feed),
                    count.min(steps).min(8),
                    budget,
                ) {
                    for (face, colour) in nested.faces {
                        let [a, b, c] = face.map(|p| site.apply(p));
                        window.face([a, b, c, c], colour);
                    }
                }
                continue;
            }
            let k = link.width.min(link.height) / (2. * link.radius);
            for &[x, y, w, h] in ws.preview.iter().filter(|p| inside(link, **p)).take(64) {
                let px = (x - link.arrival[0]) * k;
                let py = link.height * 0.5 - (y - link.arrival[1]) * k;
                window.face(quad(px, py, w * k, h * k, 0.02), 0x93b4d2);
            }
        }
    }
    Some(window)
}

#[test]
fn the_second_opening_can_show_a_globe_but_never_a_cycle_or_third_view() {
    use crate::workspace::{
        self,
        space::{KEY, tests::sample},
    };
    use lince_content::harness::{StageDouble, headless_content};
    use lince_scene::{NewWorkspace, Scene, SceneOp, Value, Workspace};
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (content, block) = headless_content(fonts).unwrap();
    let mut d = StageDouble::new(content, block, [1280., 720.]);
    let ids = [
        Pid::generate(),
        Pid::generate(),
        Pid::generate(),
        Pid::generate(),
    ];
    let mut scene = Scene::new();
    for (i, pid) in ids.into_iter().enumerate() {
        let mut earth = sample();
        let e = &mut earth.globe.entrances[0];
        e.target = ids[(i + 1) % ids.len()].ulid();
        e.site = [51.17890, -1.8262];
        e.arrival = [51.17886, -1.8262, 1.68];
        e.heading = 0.;
        e.depth = 2;
        e.radius = 40.;
        e.reveal = 12.;
        e.one_way = true;
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, "Doors", i as _),
                settings: vec![(
                    KEY.into(),
                    Value::Text(serde_json::to_string(&earth).unwrap().into()),
                )],
            })))
            .unwrap();
    }
    let mut feed = Feed::from_scene(&scene, ids[0], crate::commands::table(), Default::default());
    for (i, pid) in ids.into_iter().enumerate() {
        feed.placed(pid, i as u8, Default::default());
    }
    let (_ext, adder) = crate::adding::Ext::new(None, 0, ids[0], None).unwrap();
    let components = lince_workspace::Workspace::install(d.w(), Default::default());
    let _ops = workspace::install(d.w(), &components, feed, adder);
    d.send(lince_wire::UiEvent::ItemBlock {
        first: 100,
        count: 128,
    });
    d.pump();
    d.w().run_timers(lince_wire::now_ns() + 20_000_000);
    let w = d.w();
    let sh = w.ext::<Shared>().unwrap();
    let child = host(w, ids[1]).unwrap();
    let entrance = host(w, ids[0]).unwrap().data.borrow().globe.entrances[0].clone();
    let inspect = || {
        let mut budget = Budget::default();
        let result = preview(
            &child,
            ids[0],
            &entrance,
            V::new(0., 1.68, 3.),
            (w, &sh.feed.borrow()),
            6,
            &mut budget,
        )
        .unwrap();
        (result.faces.len(), budget.openings)
    };
    let (chain, additional) = inspect();
    assert_eq!(additional, 1);
    child.data.borrow_mut().globe.entrances[0].target = ids[0].ulid();
    let (cycle, additional) = inspect();
    assert_eq!(additional, 0);
    assert!(chain > cycle);
    for pid in ids {
        let view = host(w, pid).unwrap();
        assert!(!view.moving.get());
        assert!(view.islands.borrow().is_empty());
        assert!(view.doors.preview.borrow().is_none());
    }
}

#[test]
fn the_whole_preview_tree_shares_one_budget() {
    let mut budget = Budget::default();
    assert_eq!(budget.admit(f64::NAN), None);
    assert_eq!(budget.admit(1.), Some(16));
    for _ in 0..3 {
        assert_eq!(budget.admit(0.25), Some(3));
    }
    assert_eq!(budget.admit(0.1), None);
    assert_eq!(budget.fraction, 0.25);
}

#[test]
fn aperture_clips_the_destination_to_the_opening_and_follows_the_eye() {
    let mut window = Window {
        eye: V::new(0., 1., 3.),
        width: 2.,
        height: 2.,
        radius: 10.,
        faces: vec![],
    };
    let p = V::new(0., 1., -3.);
    assert_eq!(window.project(p).x, 0.);
    window.eye.x = 0.8;
    assert!(window.project(p).x > 0.39);
    let quad = |z| [[-4., -3.], [4., -3.], [4., 5.], [-4., 5.]].map(|[x, y]| V::new(x, y, z));
    window.face(quad(-15.), 0);
    window.face(quad(2.), 0);
    assert!(window.faces.is_empty());
    window.face(quad(-2.), 0);
    assert_eq!(window.faces.len(), 2);
    for (face, _) in window.faces {
        for point in face {
            assert!(point.x.abs() <= 1. && (0.0..=2.).contains(&point.y));
        }
    }
}
