use super::super::spatial_sample::{Scene, cube, shade};
use super::studio::Condition;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::{
    look,
    slider::{self, SliderDef},
};
use lince_laboratory::geist::{
    engineering, learning,
    runtime::{Room, Sample},
    scenarios::{self, bridge, chair},
    site::{self, stock::Component},
    wind,
    worker::{Capture, Evidence, Subject},
};
use lince_wire::scale::{ScaleMesh, ScaleView};
use lince_world::{
    math::{DVec3, Quat, Vec3},
    mesh::vertex,
    world::Pose,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

pub(crate) mod proxy;

const SIZE: [u32; 2] = [720, 384];
const MAX_SAMPLES: usize = 241;
const AMBER: u32 = 0xff3acaff;
const WATER: u32 = 0xffd7a149;
const WOOD: u32 = 0xff5789be;
const STEEL: u32 = 0xff867264;
const WHITE: u32 = 0xffeeeae5;
const MINT: u32 = 0xff9dd873;

struct Frame {
    main: Arc<ScaleView>,
    alternate: Arc<ScaleView>,
    caption: Arc<str>,
}

pub(super) struct Timeline {
    frames: Vec<Frame>,
    start: usize,
    main: &'static str,
    alternate: &'static str,
    legend: &'static str,
}

impl PartialEq for Timeline {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

pub(super) fn build(w: &mut World, page: NodeIdx) -> Signal<Option<Arc<Timeline>>> {
    let result = w.signal(None::<Arc<Timeline>>);
    look::keyed(
        w,
        page,
        move |w| w.get(result).into_iter().collect::<Vec<Arc<Timeline>>>(),
        |w, parent, timeline| {
            let body = look::column(w, parent, 5.);
            let last = timeline.frames.len() - 1;
            let position = w.signal(timeline.start.min(last) as f64);
            let alternate = w.signal(false);
            let names: [Arc<str>; 2] = [timeline.main.into(), timeline.alternate.into()];
            look::value_label(
                w,
                body,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::SMALL,
                look::MUTED,
                "Geist scene view",
                move |w| names[usize::from(w.get(alternate))].clone(),
            );
            let layer = w.scale_layer(body, SIZE);
            let drawing = timeline.clone();
            w.effect(move |w| {
                let index = (w.get(position) as usize).min(last);
                let frame = &drawing.frames[index];
                let view = if w.get(alternate) {
                    &frame.alternate
                } else {
                    &frame.main
                };
                w.update_scale_view(layer, Arc::clone(view));
            });
            let text = timeline.clone();
            look::value_label(
                w,
                body,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::BODY,
                look::INK,
                "Geist scene sample",
                move |w| {
                    let i = (w.get(position) as usize).min(last);
                    text.frames[i].caption.clone()
                },
            );
            if last == 0 && timeline.main == timeline.alternate {
                look::paragraph(w, body, look::SMALL, look::MUTED, timeline.legend);
                return body;
            }
            if last > 0 {
                let definition = SliderDef::new(0., last as f64, 1., 0, "");
                let _ = slider::slider(w, body, "Geist timeline", definition, position);
            }
            let controls = look::wrap_row(w, body);
            let playing = w.signal(false);
            if last > 0 {
                look::button(w, controls, "Play", move |w| {
                    if w.peek(position) == Some(last as f64) {
                        w.set(position, 0.);
                    }
                    w.set(playing, true);
                });
                look::button(w, controls, "Pause", move |w| w.set(playing, false));
                w.effect(move |w| {
                    if !w.get(playing) {
                        return;
                    }
                    let next = w.get(position) + 1.;
                    if next > last as f64 {
                        w.set(playing, false);
                        return;
                    }
                    let timer = w.after(40_000_000, move |w| w.set(position, next));
                    w.on_cleanup(move |w| w.cancel_timer(timer));
                });
            }
            for (title, delta) in [
                ("Start", -(last as f64)),
                ("Previous", -1.),
                ("Next step", 1.),
                ("End", last as f64),
            ] {
                look::button(w, controls, title, move |w| {
                    let before = w.peek(position).unwrap_or(0.);
                    w.set(playing, false);
                    w.set(position, (before + delta).clamp(0., last as f64));
                });
            }
            for (label, state) in [(timeline.main, false), (timeline.alternate, true)] {
                look::button(w, controls, label, move |w| w.set(alternate, state));
            }
            look::paragraph(w, body, look::SMALL, look::MUTED, timeline.legend);
            body
        },
    );
    result
}

pub(super) fn prepare(
    capture: &Capture,
    index: usize,
    condition: Option<Condition>,
) -> Option<Arc<Timeline>> {
    let timeline = match (&capture.input.subject, &capture.report.evidence) {
        (Subject::Site(study), Evidence::Site(report)) => {
            hillside(study, report.alternatives.get(index)?)?
        }
        (Subject::Household(study), Evidence::Household(h)) => household(study, h)?,
        (_, Evidence::Room(r)) => room(&r.actual, &r.ordinary)?,
        (_, Evidence::Clock(c)) => timekeeping(c),
        (_, Evidence::Learning(r)) => motions(r)?,
        (_, Evidence::Engineering(e)) => circuitry(&e.board)?,
        (_, Evidence::Wind(w)) => wind_trial(w, index, condition.unwrap_or(Condition::Reference))?,
        (_, Evidence::Chair(c)) => {
            seat(c.branches.get(index)?, condition.unwrap_or(Condition::Tile))?
        }
        (_, Evidence::Bridge(b)) => crossing(b, b.trials.get(index)?)?,
        (_, Evidence::Tank(t)) => water(t)?,
        _ => return None,
    };
    (!timeline.frames.is_empty()).then(|| Arc::new(timeline))
}

fn sphere() -> Arc<ScaleMesh> {
    static MESH: OnceLock<Arc<ScaleMesh>> = OnceLock::new();
    Arc::clone(MESH.get_or_init(|| {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for row in 0..=12u32 {
            let (z, r) = ((row as f32 / 12. - 0.5) * std::f32::consts::PI).sin_cos();
            for col in 0..24u32 {
                let (s, c) = (col as f32 * std::f32::consts::TAU / 24.).sin_cos();
                let n = Vec3::new(c * r, s * r, z);
                vertices.push(vertex(n * 0.5, n, [0.; 2], [1.; 4]));
                if row != 12 {
                    let a = row * 24 + col;
                    let b = row * 24 + (col + 1) % 24;
                    indices.extend([a, b, b + 24, a, b + 24, a + 24]);
                }
            }
        }
        Arc::new(ScaleMesh {
            vertices: vertices.into(),
            indices: indices.into(),
        })
    }))
}

fn bar(scene: &mut Scene, a: [f64; 3], b: [f64; 3], width: f32, tint: u32) {
    if (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-8 {
        let length = (a[2] - b[2]).abs() as f32;
        if length > 0. {
            scene.add(
                cube(),
                [a[0], a[1], (a[2] + b[2]) * 0.5],
                [width, width, length],
                tint,
            );
        }
    } else {
        scene.line(a, b, width, tint);
    }
}

fn indices(n: usize) -> impl Iterator<Item = usize> {
    let count = n.min(MAX_SAMPLES);
    (0..count).map(move |i| i * n.saturating_sub(1) / count.saturating_sub(1).max(1))
}

#[derive(Default)]
struct Stage {
    cleared: BTreeSet<u64>,
    installed: BTreeSet<u64>,
    yard: BTreeMap<u64, u64>,
    traced: BTreeSet<u64>,
    graded: bool,
    garden: bool,
}

impl Stage {
    fn advance(&mut self, study: &site::Study, plan: &site::Plan, step: &site::Step) {
        let Some(id) = step.transaction else { return };
        let Some(receipt) = plan
            .ledger
            .postings()
            .iter()
            .find(|r| r.change.transaction == id)
        else {
            return;
        };
        for input in &receipt.change.inputs {
            if plan.reservations.contains_key(&input.lot) {
                self.cleared.insert(input.lot);
            }
            if let Some(amount) = self.yard.get_mut(&input.lot) {
                *amount = amount.saturating_sub(input.grams);
            }
        }
        self.yard.retain(|_, g| *g != 0);
        for output in &receipt.change.outputs {
            let lot = &output.lot;
            if output.from.iter().any(|p| self.traced.contains(&p.lot)) {
                self.traced.insert(lot.id);
            }
            self.graded |= lot.grams.contains_key(&Component::Mineral);
            self.garden |= lot.grams.contains_key(&Component::Topsoil);
            let Some(location) = plan.ledger.location(lot.at) else {
                continue;
            };
            let cell = location.east_north_mm.map(|v| (v / 1000) as usize);
            if cell == plan.layout.site && !lot.grams.contains_key(&Component::Mineral) {
                self.installed.insert(lot.id);
            } else if cell == study.yard
                && let Some(&amount) = lot.grams.get(&Component::DryWood)
            {
                self.yard.insert(lot.id, amount);
            }
        }
    }

    fn height(&self, s: &site::Study, p: &site::Plan, cell: [usize; 2]) -> f64 {
        let [x, y] = cell;
        let i = y * s.size[0] + x;
        let [a, b] = p.layout.site;
        let bed = (a + 5..a + 7).contains(&x) && (b..b + 3).contains(&y);
        if self.graded || (self.garden && bed) {
            p.terrain_m[i]
        } else {
            s.elevations_m[i]
        }
    }
}

fn hillside(study: &site::Study, plan: &site::Plan) -> Option<Timeline> {
    let beam = plan.members.first()?;
    let [width, height] = study.size;
    let n = width.checked_mul(height)?;
    if n == 0
        || width > 256
        || height > 256
        || plan.terrain_m.len() != n
        || study.elevations_m.len() != n
        || plan.steps.len() > 128
        || study.trees.len() > 256
        || study.yard[0] >= width
        || study.yard[1] >= height
        || plan.layout.site[0] >= width
        || plan.layout.site[1] >= height
        || plan
            .steps
            .iter()
            .flat_map(|s| &s.route)
            .any(|&[x, y]| x >= width || y >= height)
    {
        return None;
    }
    let mut frames = Vec::with_capacity(plan.steps.len() + 1);
    let mut stage = Stage::default();
    stage.traced.insert(beam.tree);
    let mut route: &[[usize; 2]] = &[];
    for i in 0..=plan.steps.len() {
        let caption = if i == 0 {
            format!(
                "Original survey · {} trees · {} mm continuous ridge requested",
                study.trees.iter().filter(|t| t.present).count(),
                study.brief.ridge_mm
            )
        } else {
            let step = &plan.steps[i - 1];
            stage.advance(study, plan, step);
            if !step.route.is_empty() {
                route = &step.route;
            }
            let stock = stage.yard.values().sum::<u64>() as f64 / 1000.;
            format!(
                "{} s · {} · {:.1} kg dry wood in yard · ridge from T{:02}",
                step.until_s, step.label, stock, beam.tree
            )
        };
        let draw = |detail| site_frame(study, plan, &stage, route, detail);
        frames.push(Frame {
            main: draw(false),
            alternate: draw(true),
            caption: caption.into(),
        });
    }
    Some(Timeline {
        start: frames.len() - 1,
        frames,
        main: "Whole hillside",
        alternate: "Timber cutaway",
        legend: "Gold follows the ridge from its standing tree. Blue rings mark protected trees. Grey crowns lack a measured height. White marks the last route. Step zero restores the survey.",
    })
}

fn site_frame(
    s: &site::Study,
    p: &site::Plan,
    stage: &Stage,
    route: &[[usize; 2]],
    detail: bool,
) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    let [w, h] = s.size;
    let [a, b] = p.layout.site;
    let beam = &p.members[0];
    let mid = [
        (beam.start_m[0] + beam.end_m[0]) * 0.5,
        (beam.start_m[1] + beam.end_m[1]) * 0.5,
        beam.start_m[2] - 1.2,
    ];
    let extent = w.max(h) as f64;
    let stride = if detail { 1 } else { w.max(h).div_ceil(20) };
    let (x0, x1, y0, y1) = if detail {
        (
            a.saturating_sub(4),
            (a + 9).min(w),
            b.saturating_sub(4),
            (b + 9).min(h),
        )
    } else {
        (0, w, 0, h)
    };
    let base = mid[2] - 4.;
    for y in (y0..y1).step_by(stride) {
        for x in (x0..x1).step_by(stride) {
            let cell = [x, y];
            let top = stage.height(s, p, cell);
            let dx = stride.min(x1 - x) as f64;
            let dy = stride.min(y1 - y) as f64;
            let c = [x as f64 + dx * 0.5, y as f64 + dy * 0.5];
            let depth = (top - base).max(0.1);
            let tint = if s.drainage.contains(&cell) {
                WATER
            } else if stage.garden && (a + 5..a + 7).contains(&x) && (b..b + 3).contains(&y) {
                MINT
            } else if stage.graded && cell == s.pile {
                0xff6899c5
            } else if s.obstacles.contains(&cell) {
                STEEL
            } else if stage.graded && (top - s.elevations_m[y * w + x]).abs() > 1e-6 {
                0xff89abc1
            } else if ((x + y) / stride).is_multiple_of(2) {
                0xff648565
            } else {
                0xff688b6b
            };
            scene.add(
                cube(),
                [c[0], c[1], top - depth * 0.5],
                [dx as f32, dy as f32, depth as f32],
                tint,
            );
        }
    }
    for tree in s.trees.iter().filter(|t| t.present) {
        let [x, y, _] = tree.base_m;
        if x < x0 as f64 || y < y0 as f64 || x >= x1 as f64 || y >= y1 as f64 {
            continue;
        }
        let at = [x as usize, y as usize];
        let ground = stage.height(s, p, at);
        let selected = tree.id == beam.tree;
        if stage.cleared.contains(&tree.id) {
            if !stage.graded {
                scene.add(
                    shade(true),
                    [x, y, ground + 0.08],
                    [0.45, 0.45, 0.16],
                    if selected { AMBER } else { WOOD },
                );
            }
            continue;
        }
        let height = tree.length_mm.unwrap_or(1800) as f64 / 1000.;
        let diameter = tree.profile_m.first().map_or(0.3, |r| (2. * r[1]) as f32);
        scene.add(
            shade(false),
            [x, y, ground + height * 0.5],
            [diameter, diameter, height as f32],
            if selected { AMBER } else { WOOD },
        );
        let colour = if selected {
            AMBER
        } else if tree.length_mm.is_none() {
            0x808b8b8b
        } else {
            0xff467643
        };
        scene.add(
            sphere(),
            [x, y, ground + height],
            [1.42, 1.34, 1.63],
            colour,
        );
        if tree.protected {
            for i in 0..12 {
                let point = |n: f64| {
                    let (sn, cs) = (n * std::f64::consts::TAU / 12.).sin_cos();
                    [x + 0.7 * cs, y + 0.7 * sn, ground + 0.05]
                };
                bar(
                    &mut scene,
                    point(i as f64),
                    point((i + 1) as f64),
                    0.08,
                    WATER,
                );
            }
        }
    }
    let [u, v] = s.yard;
    let yard_height = stage.height(s, p, s.yard);
    scene.add(
        cube(),
        [u as f64 + 0.5, v as f64 + 0.5, yard_height + 0.04],
        [1., 1., 0.08],
        STEEL,
    );
    for (k, (&id, &grams)) in stage.yard.iter().take(24).enumerate() {
        let length = (grams as f64 / 5000.).clamp(0.18, 4.5);
        let tint = if stage.traced.contains(&id) {
            AMBER
        } else {
            WOOD
        };
        scene.add(
            cube(),
            [
                u as f64 + 0.5,
                v as f64 + 0.12 + (k % 5) as f64 * 0.19,
                yard_height + 0.19 + (k / 5) as f64 * 0.19,
            ],
            [length as f32, 0.15, 0.15],
            tint,
        );
    }
    let path = |cell: [usize; 2]| {
        [
            cell[0] as f64 + 0.5,
            cell[1] as f64 + 0.5,
            stage.height(s, p, cell) + 0.09,
        ]
    };
    for pair in route.windows(2).take(128) {
        bar(&mut scene, path(pair[0]), path(pair[1]), 0.075, WHITE);
    }
    for panel in &p.panels {
        if !stage.installed.contains(&panel.lot) {
            continue;
        }
        if detail && panel.name != "Floor" {
            continue;
        }
        let colour = match panel.name.as_str() {
            "Roof" => 0x98999675,
            "Door" => 0xff567ea3,
            "Floor" => 0xff728aa2,
            _ => 0xff92b2cb,
        };
        scene.add(
            cube(),
            panel.centre_m,
            panel.dimensions_mm.map(|v| v as f32 / 1000.),
            colour,
        );
    }
    for timber in &p.members {
        if stage.installed.contains(&timber.lot) {
            bar(
                &mut scene,
                timber.start_m,
                timber.end_m,
                timber.section_mm[0] as f32 / 1000.,
                if timber.lot == beam.lot { AMBER } else { WOOD },
            );
        }
    }
    if detail {
        scene.view(SIZE, [mid[0] + 4.8, mid[1] - 5.9, mid[2] + 4.1], mid, 0.72)
    } else {
        let aim = [w as f64 * 0.5, h as f64 * 0.5, mid[2]];
        scene.view(
            SIZE,
            [
                aim[0] + extent * 0.31,
                aim[1] - extent,
                aim[2] + extent * 0.74,
            ],
            aim,
            0.83,
        )
    }
}

fn pendulum(scene: &mut Scene, pivot: [f64; 3], length: f64, angle: f64, radius: f64, tint: u32) {
    let [x, y, z] = pivot;
    let (s, c) = angle.sin_cos();
    let end = [x + length * s, y, z - length * c];
    bar(scene, pivot, end, 0.015, STEEL);
    scene.add(sphere(), pivot, [0.075; 3], STEEL);
    scene.add(sphere(), end, [(2. * radius) as f32; 3], tint);
}

fn lamp(scene: &mut Scene, at: [f64; 3], sample: Sample, facing: f64) {
    let [x, y, z] = at;
    scene.add(
        cube(),
        [x, y - facing * 0.045, z],
        [0.33, 0.06, 0.27],
        0xff536a3b,
    );
    scene.add(
        sphere(),
        [x, y + facing * 0.04, z],
        [0.17; 3],
        if sample.visible { AMBER } else { STEEL },
    );
    for (offset, on) in [(-0.09, sample.firmware), (0.09, sample.delivered)] {
        scene.add(
            cube(),
            [x + offset, y, z - 0.095],
            [0.04, 0.04, 0.03],
            if on { MINT } else { 0xff3e3c34 },
        );
    }
}

fn room_frame(s: Sample, length: f64) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    let height = length + 0.34;
    scene.add(cube(), [0., 0., -0.045], [2.5, 0.76, 0.09], 0xff859d9f);
    scene.add(cube(), [0., 0.17, height], [2.42, 0.10, 0.08], STEEL);
    for x in [-1.14, 1.14] {
        bar(&mut scene, [x, 0.17, 0.], [x, 0.17, height], 0.07, STEEL);
    }
    for (x, angle, tint) in [(-0.58, s.left.angle, AMBER), (0.58, s.right.angle, WATER)] {
        bar(
            &mut scene,
            [x, 0., 0.05],
            [x, 0., height - 0.05],
            0.004,
            WHITE,
        );
        pendulum(&mut scene, [x, -0.09, height], length, angle, 0.085, tint);
    }
    lamp(&mut scene, [0., 0., height * 0.67], s, -1.);
    let aim = height * 0.48;
    scene.view(
        SIZE,
        [0.19, -height.max(1.35) * 1.8, aim + 0.32],
        [0., 0., aim],
        0.76,
    )
}

fn nearest_sample(ordinary: &[Sample], at: u64) -> Option<Sample> {
    let end = ordinary.partition_point(|s| s.at_ns <= at);
    ordinary.get(end.saturating_sub(1)).copied()
}

fn visit_indices(room: &Room) -> BTreeSet<usize> {
    let trace = &room.visit;
    let mut points: BTreeSet<_> = indices(trace.samples.len()).collect();
    for &(at, _) in trace.override_edges.iter().take(32) {
        let i = trace.samples.partition_point(|s| s.at_ns < at);
        if i < trace.samples.len() {
            points.insert(i);
            points.insert(i.saturating_sub(1));
        }
    }
    points
}

fn room(actual: &Room, ordinary: &Room) -> Option<Timeline> {
    let mut frames = Vec::new();
    let mut start = None;
    let trace = &actual.visit;
    let first = trace.override_edges.first().map(|e| e.0);
    for i in visit_indices(actual) {
        let s = trace.samples[i];
        let comparison = nearest_sample(&ordinary.visit.samples, s.at_ns)?;
        if first.is_some_and(|time| s.at_ns >= time) {
            start.get_or_insert(frames.len());
        }
        frames.push(Frame {
            main: room_frame(s, trace.plan.model.length_m),
            alternate: room_frame(comparison, ordinary.visit.plan.model.length_m),
            caption: format!(
                "{:.3} s · left {:.2}° · right {:.2}° · {:.1} mA · ordinary left {:.2}°",
                s.at_ns as f64 / 1e9,
                s.left.angle.to_degrees(),
                s.right.angle.to_degrees(),
                s.current_a * 1000.,
                comparison.left.angle.to_degrees()
            )
            .into(),
        });
    }
    Some(Timeline {
        start: start.unwrap_or(frames.len() / 2),
        frames,
        main: "With behavior",
        alternate: "Ordinary room",
        legend: "Gold is the controlled hinge. Blue is the observed hinge. The two small indicators show the firmware and the delivered light signal.",
    })
}

fn mechanism(frame: f64, bob: f64, marker: f64, color: u32) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    let origin = [0., 0., 1.35];
    let axis = [0.05 * frame.sin(), 0., origin[2] - 0.05 * frame.cos()];
    let guide = |q: f64| [1.16 * q.sin(), 0.1, origin[2] - 1.16 * q.cos()];
    bar(&mut scene, origin, guide(frame), 0.022, STEEL);
    for q in [-marker, marker] {
        scene.add(sphere(), guide(q), [0.04; 3], MINT);
    }
    bar(&mut scene, [-0.65, 0., 1.4], [0.65, 0., 1.4], 0.055, WOOD);
    pendulum(&mut scene, axis, 1., bob, 0.08, color);
    scene.view(SIZE, [0.07, -2.4, 0.92], [0., 0., 0.82], 0.7)
}

fn timekeeping(c: &wind::Clock) -> Timeline {
    let frames = c
        .trace
        .iter()
        .map(|&(at, q, bob, still)| Frame {
            main: mechanism(q, bob, c.amplitude_rad, AMBER),
            alternate: mechanism(0., still, c.amplitude_rad, WATER),
            caption: format!(
                "{:.1} s · frame {:+.3}° · relative {:+.2}° · calm {:+.2}°",
                at as f64 * 1e-9,
                q.to_degrees(),
                (bob - q).to_degrees(),
                still.to_degrees()
            )
            .into(),
        })
        .collect();
    Timeline {
        frames,
        start: 40,
        main: "In wind",
        alternate: "Calibrated clock",
        legend: "The clock measures the bob relative to the frame. The two green marks show the calibrated amplitude. Timing is scored at 1 ms.",
    }
}

fn bell(r: &learning::Report, trace: &[serde_json::Value]) -> Option<Timeline> {
    let target = r.evidence["strike_rad"].as_f64()?;
    let neighbor = r.evidence["neighbor_rad"].as_f64()?;
    let late = &r.evidence["abstention_probe"]["settled"];
    let draw = |sample: &serde_json::Value| -> Option<Arc<ScaleView>> {
        let q = sample["motion"]["angle"].as_f64()?;
        let mut scene = Scene::default();
        let axis = |rad: f64| 12. * rad;
        for (rad, side, tint) in [(target, 1., MINT), (neighbor, -1., WATER)] {
            let x = axis(rad) + side * 0.28;
            bar(
                &mut scene,
                [axis(rad), 0.16, -0.35],
                [axis(rad), 0.16, 0.4],
                0.014,
                tint,
            );
            scene.add(sphere(), [x, 0., 0.075], [0.36, 0.34, 0.43], tint);
            scene.add(cube(), [x, 0., -0.073], [0.405, 0.37, 0.055], tint);
            bar(&mut scene, [x, 0., 0.25], [x, 0., 0.52], 0.035, STEEL);
        }
        scene.add(cube(), [-0.18, 0., 0.52], [2.6, 0.13, 0.085], WOOD);
        bar(&mut scene, [0., 0., 0.54], [axis(q), 0., 0.], 0.024, STEEL);
        scene.add(sphere(), [axis(q), 0., 0.], [0.16; 3], AMBER);
        Some(scene.view(SIZE, [-0.18, -2.5, 0.31], [-0.18, 0., 0.12], 0.65))
    };
    let alternate = draw(late)?;
    let mut frames = Vec::new();
    for i in indices(trace.len()) {
        let sample = &trace[i];
        let q = sample["motion"]["angle"].as_f64()?;
        frames.push(Frame {
            main: draw(sample)?,
            alternate: alternate.clone(),
            caption: format!(
                "{} ms · {} strikes · clearance {:+.4} rad · late start {} strikes",
                sample["tick"].as_u64()? * 20,
                sample["strikes"].as_u64()?,
                q - neighbor,
                late["strikes"].as_u64()?
            )
            .into(),
        });
    }
    Some(Timeline {
        frames,
        start: 0,
        main: "Bell strike",
        alternate: "Late start outcome",
        legend: "Gold shows the striker with angular motion magnified. Green marks the target and blue the neighbor. Compare the final outcome when only 20 ms remain.",
    })
}

fn motions(r: &learning::Report) -> Option<Timeline> {
    if let Some(trace) = r.evidence.get("bell_trace") {
        return bell(r, trace.as_array()?);
    }
    let mut frames = Vec::new();
    if let Some(preview) = r.evidence.get("preview").and_then(|v| v.as_array()) {
        let target = r.evidence.get("target_degrees")?.as_f64()?.to_radians();
        for i in indices(preview.len()) {
            let sample = preview.get(i)?;
            let time = sample[0].as_u64()?;
            let manual = sample[1].as_f64()?;
            let autonomous = sample[2].as_f64()?;
            frames.push(Frame {
                main: mechanism(0., autonomous, target, AMBER),
                alternate: mechanism(0., manual, target, WATER),
                caption: format!(
                    "{:.2} s · decision {} · learned {:+.2}° · hand {:+.2}°",
                    time as f64 * 1e-9,
                    time / 20_000_000,
                    autonomous.to_degrees(),
                    manual.to_degrees()
                )
                .into(),
            });
        }
        return Some(Timeline {
            frames,
            start: 0,
            main: "Learned motion",
            alternate: "Recorded take",
            legend: "Record recovery to take over at a decision. Both traces share a training start. The comparison ends when either recording ends.",
        });
    }
    let samples = r.evidence.get("samples")?.as_array()?;
    for sample in samples.iter().take(MAX_SAMPLES) {
        let frame: learning::swing::Frame = serde_json::from_value(sample.clone()).ok()?;
        let target = frame.observation.target_rad;
        frames.push(Frame {
            main: mechanism(0., frame.before.angle, target, AMBER),
            alternate: mechanism(0., frame.after.angle, target, WATER),
            caption: format!(
                "{:.2} s · {:.1} ms hold · {:+.2}° · {:?} · applied {:+.2} N·m · {:.4} J",
                frame.at_ns as f64 * 1e-9,
                frame.duration_ns as f64 * 1e-6,
                frame.before.angle.to_degrees(),
                frame.requested,
                frame.applied_nm,
                frame.work_j
            )
            .into(),
        });
    }
    Some(Timeline {
        frames,
        start: 0,
        main: "Before decision",
        alternate: "After hold",
        legend: "Each sample shows the action and its actual hold interval. Switch views to see its effect.",
    })
}

fn board_frame(bytes: &[u8]) -> Option<Arc<ScaleView>> {
    use lince_ecad::{Document, Pin, Point, Shape, Side};
    let doc = Document::reopen(bytes).ok()?;
    let d = doc.design();
    let mut scene = Scene::default();
    let point = |p: Point, z: f64| [p[0] as f64 * 1e-6, p[1] as f64 * 1e-6, z];
    let a = point(d.board.min, 0.);
    let b = point(d.board.max, 0.);
    let mid = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2., 0.];
    let span = [b[0] - a[0], b[1] - a[1]];
    scene.add(
        cube(),
        [mid[0], mid[1], -0.5],
        [span[0] as f32, span[1] as f32, 0.8],
        0xff564026,
    );
    for copper in d.board.copper.values() {
        match &copper.shape {
            Shape::Track { end, width, side } => {
                let tint = if copper.net == 2 {
                    AMBER
                } else if *side == Side::Bottom {
                    WATER
                } else {
                    MINT
                };
                bar(
                    &mut scene,
                    point(copper.at, 0.15),
                    point(*end, 0.15),
                    *width as f32 * 1e-6,
                    tint,
                );
            }
            Shape::Via { diameter, .. } => {
                let diameter = *diameter as f32 * 1e-6;
                scene.add(
                    shade(false),
                    point(copper.at, 0.2),
                    [diameter, diameter, 0.25],
                    STEEL,
                );
            }
            Shape::Region { outline, side } => {
                let tint = if *side == Side::Bottom { WATER } else { MINT };
                let (mut low, mut high) = ([i64::MAX; 2], [i64::MIN; 2]);
                for corner in outline {
                    for axis in 0..2 {
                        low[axis] = low[axis].min(corner[axis]);
                        high[axis] = high[axis].max(corner[axis]);
                    }
                }
                if outline.is_empty() {
                    continue;
                }
                let centre = [(low[0] + high[0]) / 2, (low[1] + high[1]) / 2];
                scene.add(
                    shade(false),
                    point(centre, 0.12),
                    [
                        (high[0] - low[0]) as f32 * 1e-6,
                        (high[1] - low[1]) as f32 * 1e-6,
                        0.1,
                    ],
                    tint,
                );
            }
        }
    }
    for (&instance, part) in &d.instances {
        for (&terminal, pad) in &d.parts.get(&part.part)?.terminals {
            let p = d.select(Pin { instance, terminal })?;
            let diameter = pad.diameter as f32 * 1e-6;
            scene.add(
                shade(false),
                point(p.board_at, 0.33),
                [diameter, diameter, 0.24],
                if instance == 5 { AMBER } else { WHITE },
            );
            let bore = pad.drill as f32 * 1e-6;
            if bore > 0. {
                scene.add(
                    shade(false),
                    point(p.board_at, 0.48),
                    [bore, bore, 0.07],
                    0xff24211b,
                );
            }
        }
    }
    let height = span[1].max(span[0] * 0.55) * 1.72;
    Some(scene.view(SIZE, [mid[0], mid[1] - height * 0.18, height], mid, 0.76))
}

fn circuitry(change: &engineering::BoardChange) -> Option<Timeline> {
    let frame = Frame {
        main: board_frame(&change.bytes)?,
        alternate: board_frame(&change.original)?,
        caption: format!(
            "R1 moved {:.3} mm · extracted pair {:.4} → {:.4} mΩ",
            (change.x_nm - change.original_x_nm) as f64 * 1e-6,
            change.before_ohm * 1000.,
            change.after_ohm * 1000.
        )
        .into(),
    };
    Some(Timeline {
        frames: vec![frame],
        start: 0,
        main: "Rerouted board",
        alternate: "Original board",
        legend: "R1 pads and the extended ground track are gold. Blue shows bottom copper projected onto the top view.",
    })
}

fn wind_frame(
    candidate: &wind::Alternative,
    sample: (u64, f64, f64, f64),
    gust: wind::Gust,
) -> Arc<ScaleView> {
    let (at, angle, _, torque) = sample;
    let mut scene = Scene::default();
    let mut design = candidate.design;
    if candidate
        .results
        .first()
        .and_then(|m| m.swap_ns)
        .is_some_and(|t| at <= t)
    {
        design = wind::Design::default();
    }
    let [u, v] = design.pivot_m;
    let length = design.model.length_m;
    let pivot = [u, 0., 1.25 + v];
    scene.add(cube(), [0., 0., 0.], [1.85, 0.55, 0.06], STEEL);
    bar(&mut scene, [0., 0., 0.04], [0., 0., 1.25], 0.007, WHITE);
    let rim = |i: usize| {
        let (s, c) = (std::f64::consts::TAU * i as f64 / 24.).sin_cos();
        [0.1 * c, 0.01, 1.25 + 0.1 * s]
    };
    for i in 0..24 {
        bar(&mut scene, rim(i), rim(i + 1), 0.006, WHITE);
    }
    if design.screen_loss > 0. {
        for x in [-0.28, 0.28] {
            bar(&mut scene, [x, 0., 0.06], [x, 0., 1.12], 0.024, STEEL);
        }
    }
    pendulum(
        &mut scene,
        pivot,
        length,
        angle,
        (design.area_m2 / std::f64::consts::PI).sqrt(),
        AMBER,
    );
    let speed = gust.speed(at.saturating_sub(1) / 1_000_000);
    let from = -0.82 * speed.signum();
    for h in [0.18, 0.28, 0.38] {
        let end = from + 0.052 * speed;
        bar(&mut scene, [from, 0., h], [end, 0., h], 0.017, WATER);
        for dy in [-0.04, 0.04] {
            bar(
                &mut scene,
                [end - 0.05 * speed.signum(), 0., h + dy],
                [end, 0., h],
                0.014,
                WATER,
            );
        }
    }
    if torque.abs() > 1e-6 {
        bar(
            &mut scene,
            [u, 0., pivot[2] + 0.08],
            [u + torque, 0., pivot[2] + 0.08],
            0.035,
            MINT,
        );
    }
    scene.view(SIZE, [0.12, -2.38, 0.91], [0., 0., 0.69], 0.7)
}

fn wind_trial(report: &wind::Comparison, index: usize, condition: Condition) -> Option<Timeline> {
    let (position, gust) = condition.gust()?;
    let selected = report.candidates.get(index)?;
    let passive = report
        .candidates
        .iter()
        .find(|c| c.mode == wind::Mode::Passive)?;
    let trace = &selected.results.get(position)?.trace;
    let reference = &passive.results.get(position)?.trace;
    let mut frames = Vec::new();
    let mut start = 0;
    let mut peak: f64 = 0.;
    for i in indices(trace.len()) {
        let sample = trace[i];
        let ordinary = *reference.get(i)?;
        if sample.0 != ordinary.0 {
            return None;
        }
        if sample.1.abs() > peak {
            peak = sample.1.abs();
            start = frames.len();
        }
        frames.push(Frame {
            main: wind_frame(selected, sample, gust),
            alternate: wind_frame(passive, ordinary, gust),
            caption: format!(
                "{gust:?} · {:.1} s · {:?} {:.3}° · passive {:.3}° · torque {:.3} N m",
                sample.0 as f64 / 1e9,
                selected.mode,
                sample.1.to_degrees(),
                ordinary.1.to_degrees(),
                sample.3
            )
            .into(),
        });
    }
    Some(Timeline {
        frames,
        start,
        main: "Selected design",
        alternate: "Passive reference",
        legend: "Blue shows the imposed gust and green shows torque. The white circle bounds the pivot to 10 cm. Gravity stays vertical.",
    })
}

fn chair_parts(scene: &mut Scene, origin: [f64; 3], spread: f64, point: chair::Point) {
    let [x, y, z] = origin;
    let tilt = point.tilt_deg.to_radians();
    let rot = Quat::from_axis_angle(Vec3::Y, tilt as f32);
    let base = DVec3::new(x + point.slip_m, y, z + spread * tilt.sin().abs());
    let mut part = |local: [f64; 3], size: [f32; 3], tint| {
        scene.place(
            cube(),
            Pose {
                pos: base + rot.rotate_d(DVec3::from_array(local)),
                rot,
                scale: Vec3::from_array(size),
            },
            tint,
        );
    };
    for dx in [-spread, spread] {
        for dy in [-0.15, 0.15] {
            part([dx, dy, 0.21], [0.038, 0.038, 0.42], WOOD);
        }
        part([dx, 0.15, 0.65], [0.04, 0.04, 0.43], WOOD);
    }
    part(
        [0., 0., 0.45],
        [(spread * 2. + 0.12) as f32, 0.41, 0.06],
        WOOD,
    );
    part(
        [0., 0.15, 0.82],
        [(spread * 2. + 0.10) as f32, 0.045, 0.12],
        WOOD,
    );
    part([point.ballast_m, 0., 0.36], [0.09, 0.09, 0.09], AMBER);
}

fn seat_frame(branch: &chair::Branch, p: chair::Point, push: chair::Push) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    let floor = if push.floor == chair::Floor::Timber {
        WOOD
    } else {
        0xffa6acaa
    };
    scene.add(cube(), [0., 0., -0.046], [2., 1.2, 0.09], floor);
    for i in -4..=4 {
        let x = i as f64 * 0.20;
        bar(&mut scene, [x, -0.6, 0.], [x, 0.6, 0.], 0.006, STEEL);
    }
    chair_parts(&mut scene, [0.; 3], branch.design.half_spread_m, p);
    if (100_000_000..300_000_000).contains(&p.at_ns) {
        bar(
            &mut scene,
            [-0.31 - 0.018 * push.force_n, 0., push.height_m],
            [-0.31, 0., push.height_m],
            0.022,
            WATER,
        );
        for y in [-0.05, 0.05] {
            bar(
                &mut scene,
                [-0.39, 0., push.height_m + y],
                [-0.31, 0., push.height_m],
                0.022,
                WATER,
            );
        }
    }
    scene.view(SIZE, [0.82, -1.84, 0.97], [0., 0., 0.46], 0.62)
}

fn seat(branch: &chair::Branch, condition: Condition) -> Option<Timeline> {
    let (floor, hard) = condition.push()?;
    let (trial, track) = branch.playback(floor, hard)?;
    let mut frames = Vec::new();
    for i in indices(track.assisted.len()) {
        let p = track.assisted[i];
        let free = *track.withdrawn.get(i)?;
        if p.at_ns != free.at_ns {
            return None;
        }
        frames.push(Frame {
            main: seat_frame(branch, p, trial.push),
            alternate: seat_frame(branch, free, trial.push),
            caption: format!(
                "{floor:?} {:.0} N · {:.2} s · {:?} {:.2}° / {:.1} mm · released {:.2}° / {:.1} mm",
                trial.push.force_n,
                p.at_ns as f64 / 1e9,
                branch.response,
                p.tilt_deg,
                p.slip_m * 1000.,
                free.tilt_deg,
                free.slip_m * 1000.
            )
            .into(),
        });
    }
    Some(Timeline {
        start: frames.len() / 12,
        frames,
        main: "Chair response",
        alternate: "Assistance withdrawn",
        legend: "The blue arrow shows force at the backrest. The yellow block tracks ballast. Look for more than 20 mm of slip or 5° of tilt.",
    })
}

fn bridge_frame(
    stream: &bridge::Stream,
    arrangement: &bridge::Arrangement,
    front: f64,
    offset: f64,
    road_width: f32,
) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    let half = stream.width_m * 0.5;
    let bank = stream.bank_height_m;
    for x in [-half - 1.3, half + 1.3] {
        scene.add(
            cube(),
            [x, 0., bank * 0.5],
            [2.6, 5., bank as f32],
            0xff839d78,
        );
        scene.add(
            cube(),
            [x, 0., bank + stream.approach_m * 0.5],
            [2.18, road_width, stream.approach_m as f32],
            0xff8f989b,
        );
    }
    scene.add(
        cube(),
        [0., 0., stream.water_depth_m * 0.5],
        [stream.width_m as f32, 5., stream.water_depth_m as f32],
        WATER,
    );
    for p in &arrangement.placements {
        let Some(stone) = stream.stones.iter().find(|s| s.id == p.stone) else {
            continue;
        };
        let [l, w, h] = stone.size;
        let size = if p.quarter_turn { [l, w, h] } else { [w, l, h] };
        scene.add(
            cube(),
            [p.centre[0], p.centre[1], p.bottom_m + h * 0.5],
            size.map(|v| v as f32),
            if p.stone == 3 { AMBER } else { 0xffafa69d },
        );
    }
    let floor = bank + stream.approach_m;
    scene.add(
        cube(),
        [front - stream.wheelbase_m * 0.5, offset, floor + 0.30],
        [
            stream.wheelbase_m as f32 + 0.22,
            stream.track_m as f32,
            0.22,
        ],
        WOOD,
    );
    for x in [front, front - stream.wheelbase_m] {
        for y in [offset - stream.track_m * 0.5, offset + stream.track_m * 0.5] {
            let support = x.abs() >= half
                || arrangement.placements.iter().any(|p| {
                    stream
                        .stones
                        .iter()
                        .find(|s| s.id == p.stone)
                        .is_some_and(|s| {
                            let [l, w, h] = s.size;
                            let (length, width) = if p.quarter_turn { (l, w) } else { (w, l) };
                            (x - p.centre[0]).abs() <= length * 0.5
                                && (y - p.centre[1]).abs() <= width * 0.5
                                && (p.bottom_m + h - floor).abs() <= 0.01
                        })
                });
            scene.add(
                sphere(),
                [x, y, floor + 0.11],
                [0.23, 0.1, 0.23],
                if support { STEEL } else { 0xff4747e7 },
            );
        }
    }
    scene.view(SIZE, [3.06, -4.80, 3.65], [0., 0., 0.73], 0.68)
}

fn crossing(b: &bridge::Comparison, t: &bridge::Trial) -> Option<Timeline> {
    let stream = b.inspection_stream();
    let placements = &t.arrangement.placements;
    let times = stream.traversal_times(placements).ok()?;
    if times.len() as u64 != t.centered.steps || t.offset.steps != t.centered.steps {
        return None;
    }
    let edge = t.centered.offset_m.abs().max(t.offset.offset_m.abs()) + stream.track_m * 0.5 + 0.05;
    let mut half_width = edge;
    for p in placements {
        let stone = stream.stones.iter().find(|s| s.id == p.stone)?;
        let width = if p.quarter_turn {
            stone.size[1]
        } else {
            stone.size[0]
        };
        half_width = half_width.max(p.centre[1].abs() + width * 0.5);
    }
    let road_width = (2. * half_width) as f32;
    let mut frames = Vec::new();
    for i in indices(times.len()) {
        let time = times[i];
        let front = (time * stream.speed_m_s).min(stream.width_m + stream.wheelbase_m)
            - stream.width_m * 0.5;
        frames.push(Frame {
            main: bridge_frame(
                &stream,
                &t.arrangement,
                front,
                t.centered.offset_m,
                road_width,
            ),
            alternate: bridge_frame(
                &stream,
                &t.arrangement,
                front,
                t.offset.offset_m,
                road_width,
            ),
            caption: format!(
                "{time:.2} s · {} kg · centered {:?} · offset {:?} · {:.3} m³/s",
                stream.cart_kg, t.centered.outcome, t.offset.outcome, t.centered.discharge_m3_s
            )
            .into(),
        });
    }
    Some(Timeline {
        start: frames.len() / 2,
        frames,
        main: "Centered crossing",
        alternate: "Offset crossing",
        legend: if b.stream.is_some() {
            "The cart follows its prescribed path. Gold marks stone 3. Red wheels have no support. The water layer shows modeled depth."
        } else {
            "This older trial omitted the channel and stones. The preview reconstructs the original reference fixture."
        },
    })
}

fn tanks(run: &[scenarios::Tank], phase: usize) -> Option<Arc<ScaleView>> {
    let mut scene = Scene::default();
    scene.add(cube(), [0., 0., -0.045], [3.4, 1., 0.09], STEEL);
    for (i, x) in [-1., 0., 1.].into_iter().enumerate() {
        let t = run.get(i)?;
        let amount = match phase {
            0 => 4,
            1 => t.at_60_l,
            _ => t.at_90_l,
        };
        let height = f64::from(amount) / 10.;
        scene.add(
            cube(),
            [x, 0., height * 0.5],
            [0.61, 0.56, height as f32],
            WATER,
        );
        for dx in [-0.33, 0.33] {
            bar(&mut scene, [x + dx, 0., 0.], [x + dx, 0., 1.0], 0.04, WHITE);
        }
        bar(
            &mut scene,
            [x - 0.33, -0.29, 0.6],
            [x + 0.33, -0.29, 0.6],
            0.027,
            if amount >= 6 { MINT } else { AMBER },
        );
    }
    Some(scene.view(SIZE, [0.42, -3.11, 1.33], [0., 0., 0.47], 0.69))
}

fn water(trials: &[scenarios::Tank]) -> Option<Timeline> {
    let mut frames = Vec::new();
    for (i, label) in ["Opening level", "60 s before feedback", "90 s deadline"]
        .into_iter()
        .enumerate()
    {
        frames.push(Frame {
            main: tanks(trials, i)?,
            alternate: tanks(trials.get(3..)?, i)?,
            caption: format!("{label} · wait, pump immediately, reconsider at 60 s").into(),
        });
    }
    Some(Timeline {
        frames,
        start: 2,
        main: "Committed rain",
        alternate: "Withhold rain",
        legend: "Each tank has a 10 L capacity. Green marks a met 6 L target. Gold marks a shortfall.",
    })
}

fn household(study: &site::Study, h: &scenarios::Household) -> Option<Timeline> {
    let plan = h.site.alternatives.get(h.index)?;
    let mut timeline = hillside(study, plan)?;
    let [x, y] = plan.layout.site;
    let floor = *plan.terrain_m.get(y * study.size[0] + x)?;
    let room_point = |[e, n, z]: [f64; 3]| {
        let (dx, dy) = (e - x as f64, n - y as f64);
        if plan.layout.rotated {
            [dy, 3. - dx, z - floor]
        } else {
            [dx, dy, z - floor]
        }
    };
    let at = |name: &str| {
        h.inventory
            .iter()
            .find(|f| f.name == name)
            .filter(|f| h.ledger.lot(f.lot).is_some())
            .map(|f| room_point(f.at_m))
    };
    let left = at("Left pendulum")?;
    let right = at("Right pendulum")?;
    let light = at("Lamp and controller")?;
    let chair_at = at("Chair frame")?;
    let clock_at = at("Clock")?;
    let spread = h.chair.branches.first()?.design.half_spread_m;
    let draw = |sample: Sample| {
        let mut scene = Scene::default();
        scene.add(cube(), [2., 1.5, -0.04], [4., 3., 0.08], 0xff879eb4);
        scene.add(cube(), [2., -0.02, 1.18], [4., 0.04, 2.36], 0xffa3bfd9);
        for m in &plan.members {
            bar(
                &mut scene,
                room_point(m.start_m),
                room_point(m.end_m),
                0.10,
                if m.lot == plan.members[0].lot {
                    AMBER
                } else {
                    WOOD
                },
            );
        }
        for (pivot, angle, tint) in [
            (left, sample.left.angle, AMBER),
            (right, sample.right.angle, WATER),
        ] {
            pendulum(
                &mut scene,
                pivot,
                h.visit.actual.visit.plan.model.length_m,
                angle,
                0.078,
                tint,
            );
        }
        lamp(&mut scene, light, sample, 1.);
        chair_parts(&mut scene, chair_at, spread, chair::Point::default());
        scene.add(cube(), clock_at, [0.32, 0.15, 0.40], WOOD);
        let [cx, cy, cz] = clock_at;
        scene.add(sphere(), [cx, cy + 0.08, cz], [0.24, 0.06, 0.24], WHITE);
        bar(
            &mut scene,
            [cx, cy + 0.12, cz],
            [cx, cy + 0.12, cz + 0.09],
            0.012,
            STEEL,
        );
        scene.view(SIZE, [2.26, 6.1, 2.1], [2., 0.62, 1.15], 0.59)
    };
    let trace = &h.visit.actual.visit;
    let first = trace.override_edges.first().map(|e| e.0);
    let mut initial = None;
    for i in visit_indices(&h.visit.actual) {
        let sample = trace.samples[i];
        let ordinary = nearest_sample(&h.visit.ordinary.visit.samples, sample.at_ns)?;
        if first.is_some_and(|at| sample.at_ns >= at) {
            initial.get_or_insert(timeline.frames.len());
        }
        timeline.frames.push(Frame {
            main: draw(sample),
            alternate: draw(ordinary),
            caption: format!(
                "Visit +{:.3} s · left {:.2}° · ordinary {:.2}° · {:.1} mA · {} delivered lots",
                sample.at_ns as f64 / 1e9,
                sample.left.angle.to_degrees(),
                ordinary.left.angle.to_degrees(),
                sample.current_a * 1000.,
                h.inventory.len()
            )
            .into(),
        });
    }
    timeline.start = initial.unwrap_or(timeline.start);
    timeline.main = "Site and visit";
    timeline.alternate = "Cutaway and ordinary visit";
    timeline.legend = "Step from the original survey through construction into the furnished room. Gold traces the ridge from its tree, then marks the controlled hinge. The alternate view withdraws the behavior during the visit.";
    Some(timeline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_preview_uses_captured_water_depth_and_marks_reconstructed_scenes() {
        let mut result = bridge::compare().unwrap();
        let preview = |result: &bridge::Comparison| crossing(result, &result.trials[0]).unwrap();
        let original = preview(&result);
        result.stream.as_mut().unwrap().water_depth_m *= 0.5;
        let changed = preview(&result);
        assert_ne!(changed.frames[0].main, original.frames[0].main);
        result.stream = None;
        let older = preview(&result);
        assert!(older.legend.contains("reconstructs"));
        assert_eq!(older.frames[0].main, original.frames[0].main);
    }

    #[test]
    fn crossing_replay_uses_the_captured_approach_and_actual_last_sample() {
        let mut result = bridge::compare().unwrap();
        let stream = result.stream.as_mut().unwrap();
        stream.approach_m = 0.24;
        stream.speed_m_s = 0.37;
        stream.track_m = 1.4;
        let trial = &mut result.trials[0];
        let pieces = &trial.arrangement.placements;
        trial.centered = bridge::cross(stream, pieces, 0., false).unwrap();
        trial.offset = bridge::cross(stream, pieces, 0.15, false).unwrap();
        let duration = (stream.width_m + stream.wheelbase_m) / stream.speed_m_s;
        let view = crossing(&result, &result.trials[0]).unwrap();
        let approach = view.frames[0]
            .main
            .instances
            .iter()
            .find(|p| p.tint == 0xff8f989b)
            .unwrap();
        assert_eq!(approach.model[10], 0.24);
        assert!(approach.model[5] >= 1.8);
        assert!(
            view.frames[view.start]
                .main
                .instances
                .iter()
                .any(|p| p.tint == 0xff4747e7)
        );
        assert!(
            view.frames
                .last()
                .unwrap()
                .caption
                .starts_with(&format!("{duration:.2} s"))
        );
        result.trials[0].centered.steps -= 1;
        assert!(crossing(&result, &result.trials[0]).is_none());
    }

    #[test]
    fn snapshots_share_meshes_and_can_cross_the_coordinator_boundary() {
        fn send_sync<T: Send + Sync + 'static>() {}
        send_sync::<Timeline>();
        assert!(Arc::ptr_eq(&sphere(), &sphere()));
        let study = site::Study::default();
        let report = site::homestead(&study).unwrap();
        let p = &report.alternatives[0];
        let view = hillside(&study, p).unwrap();
        assert_eq!(view.frames.len(), p.steps.len() + 1);
        assert_ne!(view.frames[0].main, view.frames[view.start].main);
        assert_ne!(
            view.frames[view.start].main,
            view.frames[view.start].alternate
        );
        assert!(
            view.frames[view.start]
                .alternate
                .instances
                .iter()
                .any(|i| i.tint == AMBER)
        );
    }

    #[test]
    fn no_sampling_past_the_capture() {
        for n in [0, 1, 2, 240, 241, 242, 4096] {
            let samples: Vec<_> = indices(n).collect();
            assert!(samples.len() <= MAX_SAMPLES);
            assert_eq!(samples.last().copied(), n.checked_sub(1));
            assert!(samples.windows(2).all(|p| p[0] < p[1]));
        }
    }
}

fn pair(active: f64, rule: f64) -> Arc<ScaleView> {
    let mut scene = Scene::default();
    scene.add(cube(), [0., 0.12, 1.38], [3.3, 0.13, 0.105], WOOD);
    for (x, q, color) in [(-1.12, active, AMBER), (1.12, rule, WATER)] {
        let pivot = [x, 0., 1.35];
        bar(&mut scene, pivot, [x, 0.16, 0.35], 0.012, MINT);
        for i in -6..=6 {
            let t = i as f64 * std::f64::consts::FRAC_PI_6;
            scene.add(
                sphere(),
                [x + t.sin(), 0.15, 1.35 - t.cos()],
                [0.028; 3],
                STEEL,
            );
        }
        pendulum(&mut scene, pivot, 1., q, 0.10, color);
    }
    scene.view(SIZE, [0., -4.1, 1.4], [0., 0., 1.3], 0.68)
}

pub(super) fn lesson(degrees: i64) -> Arc<Timeline> {
    let angle = (degrees as f64).to_radians();
    let main = pair(angle, angle);
    Arc::new(Timeline {
        frames: vec![Frame {
            alternate: main.clone(),
            main,
            caption: format!("Test setup · both start at {degrees:+}° with zero velocity").into(),
        }],
        start: 0,
        main: "Pendulum challenge",
        alternate: "Pendulum challenge",
        legend: "Gold is your controller. Blue is the written rule. The green lines mark the resting position. Try the rule first, then teach Geist to match it.",
    })
}

pub(super) fn challenge(
    active: &lince_laboratory::geist::control::trial::Comparison,
    rule: &lince_laboratory::geist::control::trial::Comparison,
) -> Option<Timeline> {
    if active.frames.is_empty()
        || active.frames.len() != rule.frames.len()
        || !active
            .frames
            .iter()
            .zip(&rule.frames)
            .all(|(a, b)| a.at == b.at)
    {
        return None;
    }
    let mut frames = Vec::new();
    for i in indices(active.frames.len()) {
        let a = &active.frames[i];
        let q = *a.state.first()?;
        let r = *rule.frames[i].state.first()?;
        let free = *a.ordinary.first()?;
        frames.push(Frame {
            main: pair(q, r),
            alternate: pair(q, free),
            caption: format!(
                "{:.3} s · controller {:+.2}° · rule {:+.2}° · free {:+.2}°",
                a.at as f64 * 1e-9,
                q.to_degrees(),
                r.to_degrees(),
                free.to_degrees()
            )
            .into(),
        });
    }
    Some(Timeline {
        frames,
        start: 0,
        main: "Against rule",
        alternate: "Against free swing",
        legend: "Left in gold is the tested controller. Right in blue is the chosen comparison. The green lines mark zero. Both trials use the same start and clock.",
    })
}

pub(super) fn comparison(
    problem: &lince_laboratory::geist::control::trial::Problem,
    comparison: &lince_laboratory::geist::control::trial::Comparison,
) -> Option<Timeline> {
    use lince_laboratory::geist::control::trial::World;
    let snap = problem.world.snapshot().ok()?;
    let port = problem.goal.port;
    let channel = snap.schema.inputs.get(port)?;
    let goal = problem.goal.target;
    let mut span = 1e-8f64;
    for f in &comparison.frames {
        span = span
            .max((f.state.get(port)? - goal).abs())
            .max((f.ordinary.get(port)? - goal).abs());
    }
    if !span.is_finite() {
        return None;
    }
    let mut frames = Vec::new();
    for i in indices(comparison.frames.len()) {
        let f = &comparison.frames[i];
        let render = |values: &[f64], color: u32| {
            if let World::Hinge { target_rad, .. } = &problem.world {
                return mechanism(0., values[0], *target_rad, color);
            }
            let mut scene = Scene::default();
            let z = ((values[port] - goal) / span).clamp(-1., 1.);
            bar(&mut scene, [-1.6, 0., 0.], [1.6, 0., 0.], 0.018, MINT);
            bar(&mut scene, [-1.4, 0., -1.1], [-1.4, 0., 1.1], 0.02, STEEL);
            if matches!(problem.world, World::Hover { .. }) && port == 0 {
                scene.add(cube(), [0., 0., z], [0.85, 0.36, 0.07], color);
                scene.add(cube(), [0., 0., z + 0.07], [0.31, 0.25, 0.08], STEEL);
            } else {
                bar(&mut scene, [0., 0., 0.], [0., 0., z], 0.12, color);
                scene.add(sphere(), [0., 0., z], [0.15; 3], color);
            }
            scene.view(SIZE, [0., -3.6, 0.35], [0., 0., 0.], 0.75)
        };
        frames.push(Frame {
            main: render(&f.state, AMBER),
            alternate: render(&f.ordinary, WATER),
            caption: format!(
                "{:.3} s · {} {:.5} {} · ordinary {:.5} · {:?} · model {:?} · applied {:?}",
                f.at as f64 * 1e-9,
                channel.name,
                f.state[port],
                channel.unit,
                f.ordinary[port],
                f.decision,
                &f.output[..f.output.len().min(4)],
                &f.action[..f.action.len().min(4)]
            )
            .into(),
        });
    }
    if frames.is_empty() {
        return None;
    }
    Some(Timeline {
        frames,
        start: 0,
        main: "Controller",
        alternate: "Ordinary",
        legend: if comparison.predicted {
            "Both traces use the same predictive model. The green reference marks the chosen target. Validate the result at the feature."
        } else {
            "Both simulations start together. Scrub to compare interventions with ordinary motion at the same instant."
        },
    })
}

pub(super) fn learning_history(
    session: &lince_laboratory::geist::control::project::Session,
) -> Option<Timeline> {
    use lince_laboratory::geist::control::project::Method;
    let history = session.checkpoint.history();
    let last = history.last()?.epoch.max(1);
    let held = history.iter().any(|e| e.validation.is_some());
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for value in history
        .iter()
        .flat_map(|e| [Some(e.training), e.validation])
        .flatten()
    {
        lo = lo.min(value);
        hi = hi.max(value);
    }
    let range = hi - lo;
    if !range.is_finite() {
        return None;
    }
    let z = |x: f64| {
        if range > 0. {
            1.8 * ((x - lo) / range - 0.5)
        } else {
            0.
        }
    };
    let x = |epoch: u32| 3.4 * (f64::from(epoch) / f64::from(last) - 0.5);
    let n = history.len().min(80);
    let mut keep = (0..n)
        .map(|i| i * (history.len() - 1) / (n - 1).max(1))
        .collect::<BTreeSet<_>>();
    if let Some(index) = history.iter().position(|e| e.epoch == session.best_epoch) {
        keep.insert(index);
    }
    let points = keep.into_iter().map(|i| &history[i]).collect::<Vec<_>>();
    let mut frames = Vec::new();
    for row in &points {
        let chart = |validation: bool| {
            let mut scene = Scene::default();
            for h in [-0.9, 0., 0.9] {
                bar(&mut scene, [-1.72, 0.03, h], [1.72, 0.03, h], 0.008, STEEL);
            }
            for (validation_curve, color) in [(false, AMBER), (true, WATER)] {
                if validation_curve && !held {
                    continue;
                }
                let value = |e: &lince_laboratory::geist::control::train::Epoch| {
                    if validation_curve {
                        e.validation
                    } else {
                        Some(e.training)
                    }
                };
                let width = if validation == validation_curve {
                    0.024
                } else {
                    0.011
                };
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if let (Some(y), Some(v)) = (value(a), value(b)) {
                        bar(
                            &mut scene,
                            [x(a.epoch), 0., z(y)],
                            [x(b.epoch), 0., z(v)],
                            width,
                            color,
                        );
                    }
                }
                if let Some(v) = value(row) {
                    scene.add(sphere(), [x(row.epoch), -0.05, z(v)], [0.072; 3], color);
                }
            }
            let best = x(session.best_epoch);
            bar(&mut scene, [best, 0.02, -1.], [best, 0.02, 1.], 0.01, MINT);
            scene.view(SIZE, [0., -3.3, 0.], [0., 0., 0.], 0.74)
        };
        let main = chart(false);
        let alternate = if held { chart(true) } else { main.clone() };
        frames.push(Frame {
            main,
            alternate,
            caption: format!(
                "Epoch {} · training {:.6} · validation {} · best epoch {}",
                row.epoch,
                row.training,
                row.validation
                    .map_or_else(|| "unavailable".into(), |v| format!("{v:.6}")),
                session.best_epoch
            )
            .into(),
        });
    }
    Some(Timeline {
        start: frames.len() - 1,
        frames,
        main: "Training scores",
        alternate: if held {
            "Validation scores"
        } else {
            "Training only"
        },
        legend: match session.method {
            Method::Demonstrations if !held => {
                "A single episode gives a provisional fit. Record independent episodes for validation and test scores."
            }
            Method::Demonstrations => {
                "Lower loss is better. The green marker identifies the selected epoch. The two curves use the same scale."
            }
            Method::Reward => {
                "Higher return is better. The green marker identifies the selected epoch. Validation starts are held fixed."
            }
        },
    })
}
