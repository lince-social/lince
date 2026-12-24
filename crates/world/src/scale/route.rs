use super::fixture::{self, Fixture};
use super::frame::{ElementKey, FrameId, Frames, Point};
use super::unit::{self, RenderUnit};
use super::view::{self, CameraPose, FrameStats, Lens, Picture, Scratch};
use crate::math::DVec3;
use crate::population::{FRAME, Pace};
use std::time::Instant;

pub const BUDGET_NS: u64 = 1_000_000;
pub const WIDEN: f64 = 1_000.0;
pub const SECOND_FRAMES: u32 = 120;
pub const AT_BALL: f64 = 2_100.0;
pub const AT_LEAF: f64 = 1_200.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub target: Point,
    pub dir_end: DVec3,
    pub dist_end: f64,
    pub frames: u32,
}

#[derive(Clone, Copy, Debug)]
struct LegStart {
    pos: DVec3,
    forward: DVec3,
    dir: DVec3,
    dist: f64,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn slerp(a: DVec3, b: DVec3, s: f64) -> DVec3 {
    let d = a.dot(b).clamp(-1.0, 1.0);
    if d > 0.9995 {
        return a.lerp(b, s).normalize_or_zero();
    }
    let th = d.acos();
    let mut perp = b - a * d;
    if perp.length() < 1e-9 {
        perp = DVec3::new(1.0, 0.0, 0.0).cross(a);
        if perp.length() < 1e-9 {
            perp = DVec3::new(0.0, 1.0, 0.0).cross(a);
        }
    }
    let perp = perp.normalize_or_zero();
    a * (th * s).cos() + perp * (th * s).sin()
}

fn turn_z(v: DVec3, angle: f64) -> DVec3 {
    let (s, c) = angle.sin_cos();
    DVec3::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
}

fn leg_pose(st: &LegStart, leg: &Leg, i: u32) -> CameraPose {
    let t = i as f64 / leg.frames.max(1) as f64;
    let s = smooth(t);
    let dir = slerp(st.dir, leg.dir_end.normalize_or_zero(), s);
    let dist = st.dist * (leg.dist_end / st.dist).powf(s);
    let look = -dir;
    CameraPose {
        frame: leg.target.frame,
        pos: leg.target.at + dir * dist,
        forward: slerp(st.forward, look, smooth(t / 0.25)),
        up: DVec3::Z,
    }
}

#[derive(Clone, Debug)]
struct View {
    cam: CameraPose,
    root: FrameId,
    open: bool,
    pic: Picture,
    alt: Picture,
    scratch: Scratch,
}

impl View {
    fn new(cam: CameraPose, root: FrameId) -> View {
        View {
            cam,
            root,
            open: false,
            pic: Picture::new(root),
            alt: Picture::new(root),
            scratch: Scratch::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewReport {
    pub frames: u32,
    pub units: Vec<(String, RenderUnit)>,
    pub switches: u32,
    pub shift_px: f32,
    pub compared: u32,
    pub median_ns: u64,
    pub p95_ns: u64,
    pub within: u32,
    pub max_rows: u32,
    pub max_bytes: u64,
    pub max_far: u32,
    pub selected: u32,
    pub selection_wrong: u32,
    pub worst_ratio: f64,
    pub probed: u32,
    pub per_frame: Vec<(FrameStats, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub what: String,
    pub frames: u32,
    pub on_time: u32,
    pub max_step: f64,
    pub views: Vec<ViewReport>,
    pub limits: u32,
    pub notes: Vec<String>,
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = vec![format!(
            "{}: {} frames, {} of them within their 16.7 ms period.",
            self.what, self.frames, self.on_time
        )];
        for (k, v) in self.views.iter().enumerate() {
            if v.frames == 0 {
                continue;
            }
            let route = v
                .units
                .iter()
                .map(|(name, u)| format!("{name} {}", unit::length(u.metres)))
                .collect::<Vec<_>>()
                .join(" → ");
            out.push(format!("View {}: render units {route}.", k + 1));
            if let Some((name, u)) = v.units.last() {
                out.push(format!(
                    "View {} now: the {name} frame, render unit {}.",
                    k + 1,
                    u.text()
                ));
            }
            out.push(format!(
                "View {}: {} root changes, each frame drawn with both roots: entries moved at most {:.4} px ({} compared). Work a frame {:.3} ms median, {:.3} ms at p95, {} of {} frames within 1 ms; at most {} active rows, {} bytes, {} entries drawn far.",
                k + 1,
                v.switches,
                v.shift_px,
                v.compared,
                v.median_ns as f64 * 1e-6,
                v.p95_ns as f64 * 1e-6,
                v.within,
                v.frames,
                v.max_rows,
                v.max_bytes,
                v.max_far
            ));
            out.push(format!(
                "View {}: the selection drawn {} times, {} at another size; probes of the ball, the die and the far cube within {:.2e} of their size at worst ({} probed frames; the bound is 1e-3).",
                k + 1,
                v.selected,
                v.selection_wrong,
                v.worst_ratio,
                v.probed
            ));
        }
        if self.max_step > 0.0 {
            out.push(format!(
                "The camera moved at most {:.3} of its distance to the target in a frame: no break.",
                self.max_step
            ));
        }
        if self.limits > 0 {
            out.push(format!(
                "{} relative poses passed the 16-level budget and were not used.",
                self.limits
            ));
        }
        out.extend(self.notes.iter().cloned());
        out.join("\n")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    pub ball_own: f64,
    pub ball_house: f64,
    pub ball_absolute: f64,
    pub die_own: f64,
    pub die_table: f64,
    pub leaf_own: f64,
}

pub struct ScaleRoute {
    pub frames: Frames,
    pub fixture: Fixture,
    pub lens: Lens,
    pub selection: Vec<ElementKey>,
    views: Vec<View>,
    widened: bool,
}

impl ScaleRoute {
    pub fn open_with(widen: f64) -> ScaleRoute {
        let (frames, fixture) = fixture::build(widen);
        let dir = turn_z(fixture.site_dir, -1.0);
        let cam = CameraPose {
            frame: fixture.ellipsoid,
            pos: dir * (3.0 * fixture::A),
            forward: -dir,
            up: DVec3::Z,
        };
        let root = view::choose_root(&frames, fixture.space, &cam);
        let mut v1 = View::new(cam, root);
        v1.open = true;
        let v2 = View::new(cam, root);
        ScaleRoute {
            selection: vec![fixture.ball_element, fixture.die],
            frames,
            fixture,
            lens: Lens::default(),
            views: vec![v1, v2],
            widened: widen != 1.0,
        }
    }

    pub fn open() -> ScaleRoute {
        ScaleRoute::open_with(1.0)
    }

    pub fn camera(&self, k: usize) -> CameraPose {
        self.views[k].cam
    }

    pub fn unit(&self, k: usize) -> (FrameId, RenderUnit) {
        let r = self.views[k].root;
        (r, RenderUnit::of(self.frames.get(r)))
    }

    pub fn picture(&self, k: usize) -> &Picture {
        &self.views[k].pic
    }

    pub fn widened(&self) -> bool {
        self.widened
    }

    pub fn inward_legs(&self) -> Vec<Leg> {
        let fx = &self.fixture;
        vec![
            Leg {
                target: Point {
                    frame: fx.ellipsoid,
                    at: DVec3::ZERO,
                },
                dir_end: fx.site_dir,
                dist_end: 3.0 * fixture::A,
                frames: 60,
            },
            Leg {
                target: Point {
                    frame: fx.ball,
                    at: DVec3::ZERO,
                },
                dir_end: DVec3::new(0.35, -0.5, 0.8),
                dist_end: AT_BALL,
                frames: 180,
            },
        ]
    }

    pub fn toward(&self, from: FrameId, to: FrameId) -> DVec3 {
        let d = self
            .frames
            .rel(to, from)
            .map_or(DVec3::ZERO, |t| t.apply(DVec3::ZERO))
            .normalize_or_zero();
        if d == DVec3::ZERO { DVec3::Z } else { d }
    }

    pub fn far_legs(&self) -> Vec<Leg> {
        let fx = &self.fixture;
        let ball_unit = self.frames.get(fx.ball).unit.metres;
        vec![
            Leg {
                target: Point {
                    frame: fx.ball,
                    at: DVec3::ZERO,
                },
                dir_end: self.toward(fx.ball, fx.leaf),
                dist_end: 1.0e9 / ball_unit,
                frames: 120,
            },
            Leg {
                target: Point {
                    frame: fx.leaf,
                    at: DVec3::ZERO,
                },
                dir_end: DVec3::new(-0.4, 0.6, 0.7),
                dist_end: AT_LEAF,
                frames: 240,
            },
        ]
    }

    pub fn return_legs(&self) -> Vec<Leg> {
        let fx = &self.fixture;
        let leaf_unit = self.frames.get(fx.leaf).unit.metres;
        vec![
            Leg {
                target: Point {
                    frame: fx.leaf,
                    at: DVec3::ZERO,
                },
                dir_end: self.toward(fx.leaf, fx.ball),
                dist_end: 1.0e9 / leaf_unit,
                frames: 120,
            },
            Leg {
                target: Point {
                    frame: fx.ball,
                    at: DVec3::ZERO,
                },
                dir_end: DVec3::new(0.35, -0.5, 0.8),
                dist_end: AT_BALL,
                frames: 240,
            },
        ]
    }

    pub fn outward_legs(&self) -> Vec<Leg> {
        let fx = &self.fixture;
        let ball_unit = self.frames.get(fx.ball).unit.metres;
        vec![
            Leg {
                target: Point {
                    frame: fx.ball,
                    at: DVec3::ZERO,
                },
                dir_end: DVec3::new(0.1, -0.2, 1.0),
                dist_end: 2.0e7 / ball_unit,
                frames: 120,
            },
            Leg {
                target: Point {
                    frame: fx.ellipsoid,
                    at: DVec3::ZERO,
                },
                dir_end: turn_z(fx.site_dir, 1.0),
                dist_end: 3.0 * fixture::A,
                frames: 60,
            },
        ]
    }

    pub fn whole_route(&self) -> Vec<Leg> {
        let mut legs = self.inward_legs();
        legs.extend(self.far_legs());
        legs.extend(self.return_legs());
        legs.extend(self.outward_legs());
        legs
    }

    pub fn travel(
        &mut self,
        what: &str,
        legs: &[Leg],
        pace: Pace,
        on_unit: &mut dyn FnMut(&str),
    ) -> Report {
        self.travel_with(what, legs, pace, on_unit, &mut |_, _| {})
    }

    pub fn travel_with(
        &mut self,
        what: &str,
        legs: &[Leg],
        pace: Pace,
        on_unit: &mut dyn FnMut(&str),
        present: &mut dyn FnMut(&Self, Instant),
    ) -> Report {
        let mut acc = Acc::new(self.views.len());
        let mut report = Report {
            what: what.to_string(),
            ..Report::default()
        };
        acc.begin(self);
        let start = Instant::now();
        let mut i = 0u32;
        let mut previous: Option<Point> = None;
        for leg in legs {
            let cam = self.views[0].cam;
            let Ok(t) = self.frames.rel(cam.frame, leg.target.frame) else {
                report.limits += 1;
                continue;
            };
            let before = previous.and_then(|p| {
                self.frames
                    .rel(p.frame, leg.target.frame)
                    .ok()
                    .map(|r| r.apply(p.at))
            });
            previous = Some(leg.target);
            let pos = t.apply(cam.pos);
            let v = pos - leg.target.at;
            let dist = v.length().max(f64::MIN_POSITIVE);
            let st = LegStart {
                pos,
                forward: t.rot.rotate(cam.forward).normalize_or_zero(),
                dir: v * (1.0 / dist),
                dist,
            };
            let mut prev = st.pos;
            for f in 1..=leg.frames {
                let cam = leg_pose(&st, leg, f);
                let mut d = (cam.pos - leg.target.at).length();
                if let Some(b) = before {
                    d = d.min((cam.pos - b).length());
                }
                let d = d.max(f64::MIN_POSITIVE);
                report.max_step = report.max_step.max((cam.pos - prev).length() / d);
                prev = cam.pos;
                self.views[0].cam = cam;
                self.frame(&mut acc, on_unit);
                i += 1;
                let deadline = start + FRAME * i;
                present(self, deadline);
                let now = Instant::now();
                if now <= deadline {
                    report.on_time += 1;
                    if pace == Pace::RealTime {
                        std::thread::sleep(deadline - now);
                    }
                }
            }
        }
        report.frames = i;
        report.views = acc.finish();
        report
    }

    fn frame(&mut self, acc: &mut Acc, on_unit: &mut dyn FnMut(&str)) {
        let fx = &self.fixture;
        let tracked = [fx.ball_element, fx.die, fx.leaf_element];
        for (k, v) in self.views.iter_mut().enumerate() {
            if !v.open {
                continue;
            }
            let a = &mut acc.views[k];
            let t0 = Instant::now();
            let root = view::choose_root(&self.frames, v.root, &v.cam);
            view::draw(
                &self.frames,
                &v.cam,
                root,
                self.lens,
                &mut v.scratch,
                &mut v.pic,
            );
            a.times.push(t0.elapsed().as_nanos() as u64);
            if root != v.root {
                view::draw(
                    &self.frames,
                    &v.cam,
                    v.root,
                    self.lens,
                    &mut v.scratch,
                    &mut v.alt,
                );
                let (shift, n) = view::shift_px(&v.alt, &v.pic, self.lens);
                a.report.switches += 1;
                a.report.shift_px = a.report.shift_px.max(shift);
                a.report.compared += n;
                v.root = root;
                let frame = self.frames.get(root);
                let u = RenderUnit::of(frame);
                a.report.units.push((frame.name.clone(), u));
                if k == 0 {
                    on_unit(&format!("{} frame: {}", frame.name, u.text()));
                }
            }
            let s = v.pic.stats;
            a.report.frames += 1;
            a.report.max_rows = a.report.max_rows.max(s.rows());
            a.report.max_bytes = a.report.max_bytes.max(s.bytes);
            a.report.max_far = a.report.max_far.max(s.far);
            a.report.per_frame.push((s, v.pic.digest()));
            for &key in &self.selection {
                let Some((fid, e)) = self.frames.element(key) else {
                    a.report.selection_wrong += 1;
                    continue;
                };
                let Some(d) = v.pic.entry(key).filter(|d| !d.far) else {
                    continue;
                };
                a.report.selected += 1;
                let drawn = d.scale as f64 * e.radius() * v.pic.unit.metres;
                let own = e.radius() * self.frames.get(fid).unit.metres;
                if ((drawn - own) / own).abs() > 1e-6 {
                    a.report.selection_wrong += 1;
                }
            }
            for &key in &tracked {
                if let (Some(err), Some((fid, e))) = (
                    view::probe_error(&self.frames, &v.pic, key),
                    self.frames.element(key),
                ) {
                    let size = e.size() * self.frames.get(fid).unit.metres;
                    let ratio = err * v.pic.unit.metres / size;
                    a.report.worst_ratio = a.report.worst_ratio.max(ratio);
                    a.report.probed += 1;
                }
            }
        }
    }

    pub fn second_view(&mut self, what: &str, frames: u32, pace: Pace) -> Report {
        let fx = &self.fixture;
        let dir = DVec3::new(-0.4, 0.6, 0.7).normalize_or_zero();
        let cam2 = CameraPose {
            frame: fx.leaf,
            pos: dir * AT_LEAF,
            forward: -dir,
            up: DVec3::Z,
        };
        self.views[1].open = false;
        let mut sink = |_: &str| {};
        let alone = self.hold(frames, pace, &mut sink);
        let space = self.fixture.space;
        let v2 = &mut self.views[1];
        v2.cam = cam2;
        v2.root = space;
        v2.open = true;
        let both = self.hold(frames, pace, &mut sink);
        let same = alone.views[0]
            .per_frame
            .iter()
            .zip(both.views[0].per_frame.iter())
            .all(|(a, b)| a.1 == b.1);
        let last2 = both.views[1].per_frame.last().map(|p| p.1);
        let v1_open = self.views[0].open;
        self.views[0].open = false;
        let again = self.hold(1, Pace::Unpaced, &mut sink);
        self.views[0].open = v1_open;
        let same2 = again.views[1].per_frame.last().map(|p| p.1) == last2;
        let mut r = both;
        r.what = what.to_string();
        let (r1, u1) = self.unit(0);
        let (r2, u2) = self.unit(1);
        r.notes.insert(
            0,
            format!(
                "Two views: view 1 in the {} frame, near plane {}; view 2 in the {} frame, near plane {}. View 1's draw list with view 2 open: {} {} frames alone; view 2's {} drawn alone.",
                self.frames.get(r1).name,
                unit::length(u1.near_metres()),
                self.frames.get(r2).name,
                unit::length(u2.near_metres()),
                if same { "identical to" } else { "differs from" },
                alone.frames,
                if same2 { "identical to the one" } else { "differs from the one" },
            ),
        );
        r
    }

    pub fn orbit_second(&mut self, what: &str) -> Report {
        if !self.views[1].open {
            self.second_view(what, 1, Pace::Unpaced);
        }
        let cam = &mut self.views[1].cam;
        cam.pos = turn_z(cam.pos, 0.4);
        cam.forward = -cam.pos.normalize_or_zero();
        let mut report = self.hold(1, Pace::Unpaced, &mut |_| {});
        report.what = what.to_string();
        report
    }

    fn hold(&mut self, frames: u32, pace: Pace, on_unit: &mut dyn FnMut(&str)) -> Report {
        let mut acc = Acc::new(self.views.len());
        acc.begin(self);
        let start = Instant::now();
        let mut on_time = 0;
        for i in 0..frames {
            self.frame(&mut acc, on_unit);
            let deadline = start + FRAME * (i + 1);
            let now = Instant::now();
            if now <= deadline {
                on_time += 1;
                if pace == Pace::RealTime {
                    std::thread::sleep(deadline - now);
                }
            }
        }
        Report {
            frames,
            on_time,
            views: acc.finish(),
            ..Report::default()
        }
    }

    pub fn compare_extents() -> Extents {
        let mut sink = |_: &str| {};
        let mut narrow = ScaleRoute::open_with(1.0);
        let legs = narrow.whole_route();
        let a = narrow.travel("narrow", &legs, Pace::Unpaced, &mut sink);
        let mut wide = ScaleRoute::open_with(WIDEN);
        let b = wide.travel("wide", &legs, Pace::Unpaced, &mut sink);
        let (pa, pb) = (&a.views[0].per_frame, &b.views[0].per_frame);
        let same_len = pa.len() == pb.len();
        Extents {
            frames: pa.len(),
            rows_equal: same_len
                && pa
                    .iter()
                    .zip(pb.iter())
                    .all(|(x, y)| x.0.rows() == y.0.rows()),
            bytes_equal: same_len
                && pa
                    .iter()
                    .zip(pb.iter())
                    .all(|(x, y)| x.0.bytes == y.0.bytes),
            lists_equal: same_len && pa.iter().zip(pb.iter()).all(|(x, y)| x == y),
            narrow: a,
            wide: b,
        }
    }

    pub fn widen(&mut self, what: &str) -> Report {
        let c = ScaleRoute::compare_extents();
        if !self.widened {
            let space = self.fixture.space;
            let reach = self.frames.get(space).reach;
            self.frames.set_reach(space, reach * WIDEN);
            self.widened = true;
        }
        let km = self.frames.get(self.fixture.space).unit.metres;
        let (a, b) = (&c.narrow.views[0], &c.wide.views[0]);
        let note = format!(
            "Empty outer extent {} → {}: the whole route ({} frames) replayed with each. Active rows {} in every frame, bytes {}, draw lists {}; work a frame {:.3} → {:.3} ms median, {:.3} → {:.3} ms at p95.",
            unit::length(fixture::SPACE_REACH * km),
            unit::length(fixture::SPACE_REACH * WIDEN * km),
            c.frames,
            if c.rows_equal { "equal" } else { "differ" },
            if c.bytes_equal { "equal" } else { "differ" },
            if c.lists_equal { "identical" } else { "differ" },
            a.median_ns as f64 * 1e-6,
            b.median_ns as f64 * 1e-6,
            a.p95_ns as f64 * 1e-6,
            b.p95_ns as f64 * 1e-6,
        );
        let mut r = c.wide;
        r.what = what.to_string();
        r.notes.insert(0, note);
        r
    }

    pub fn measures(&self) -> Measures {
        let fx = &self.fixture;
        let m = |(a, b): (Point, Point), frame: FrameId| {
            self.frames.measure(a, b, frame).map_or(f64::NAN, |x| x.1)
        };
        Measures {
            ball_own: m(fixture::ball_diameter(fx), fx.ball),
            ball_house: m(fixture::ball_diameter(fx), fx.house),
            ball_absolute: m(fixture::ball_diameter(fx), fx.space),
            die_own: m(fixture::die_edge(fx), fx.feature),
            die_table: m(fixture::die_edge(fx), fx.table),
            leaf_own: m(fixture::leaf_edge(fx), fx.leaf),
        }
    }

    pub fn measures_text(&self) -> String {
        let m = self.measures();
        let leaf_true = 2.0 * fixture::NODE_HALF * fixture::node_unit(fixture::NODE_LEVELS).metres;
        let um = |x: f64, truth: f64| format!("{:.4} µm", (x - truth).abs() * 1e6);
        format!(
            "Measured in their own frames: the ball {:.6} mm (off by {}), in the house frame {:.6} mm (off by {}); the die's edge {:.6} mm (off by {}), in the table frame off by {}; the far cube's edge {} (off by {}). From one absolute origin (the space frame, km) the ball would measure {:.6} mm (off by {}).",
            m.ball_own * 1e3,
            um(m.ball_own, 0.04),
            m.ball_house * 1e3,
            um(m.ball_house, 0.04),
            m.die_own * 1e3,
            um(m.die_own, 0.007),
            um(m.die_table, 0.007),
            unit::length(m.leaf_own),
            um(m.leaf_own, leaf_true),
            m.ball_absolute * 1e3,
            um(m.ball_absolute, 0.04),
        )
    }

    pub fn fixed_unit_text(&self) -> String {
        let f = RenderUnit::FIXED;
        format!(
            "With today's one fixed unit ({}), the GPU's cells reach {} from one origin while the far structure is {} away, and the near plane stays {} while the far cube is {}.",
            unit::length(f.metres),
            unit::length(f.cell_reach_metres()),
            unit::length(4.0e10),
            unit::length(f.near_metres()),
            unit::length(
                2.0 * fixture::NODE_HALF * fixture::node_unit(fixture::NODE_LEVELS).metres
            ),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Extents {
    pub frames: usize,
    pub rows_equal: bool,
    pub bytes_equal: bool,
    pub lists_equal: bool,
    pub narrow: Report,
    pub wide: Report,
}

struct Acc {
    views: Vec<ViewAcc>,
}

#[derive(Default)]
struct ViewAcc {
    report: ViewReport,
    times: Vec<u64>,
}

impl Acc {
    fn new(n: usize) -> Acc {
        Acc {
            views: (0..n).map(|_| ViewAcc::default()).collect(),
        }
    }

    fn begin(&mut self, route: &ScaleRoute) {
        for (a, v) in self.views.iter_mut().zip(route.views.iter()) {
            if v.open {
                let f = route.frames.get(v.root);
                a.report.units.push((f.name.clone(), RenderUnit::of(f)));
            }
        }
    }

    fn finish(self) -> Vec<ViewReport> {
        self.views
            .into_iter()
            .map(|mut a| {
                let mut t = a.times;
                t.sort_unstable();
                let pick = |q: f64| {
                    t.get(((t.len() as f64 - 1.0) * q).round() as usize)
                        .copied()
                        .unwrap_or(0)
                };
                a.report.median_ns = pick(0.5);
                a.report.p95_ns = pick(0.95);
                a.report.within = t.iter().filter(|&&x| x <= BUDGET_NS).count() as u32;
                a.report
            })
            .collect()
    }
}
