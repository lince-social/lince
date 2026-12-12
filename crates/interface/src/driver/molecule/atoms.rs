//! A single Å frame per specimen, with packed coordinates prepared once.
//! Both the projection and pointer test use the quantised, submitted centres.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::{TimerId, World},
};
use lince_controls::look;
use lince_specimen::{Atoms, macromolecule::MISSING_POSITION};
use lince_wire::scale::{AtomCloud, ScaleDeadline, ScaleView, atom_radius};
use lince_world::{
    camera::OrthoCamera,
    math::{DVec3, Quat, Vec3},
};
use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const SIZE: [u32; 2] = [960, 480];
const PERIOD: Duration = Duration::from_nanos(16_666_667);
const FRAMES: u32 = 360;

pub(crate) fn pack(atoms: &Atoms) -> AtomCloud {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    let mut positioned = 0;
    for (&p, &flags) in atoms.positions.iter().zip(&atoms.flags) {
        if flags & MISSING_POSITION == 0 {
            lo = lo.min(Vec3::from_array(p));
            hi = hi.max(Vec3::from_array(p));
            positioned += 1;
        }
    }
    if positioned == 0 {
        lo = Vec3::ZERO;
        hi = lo;
    }
    let origin = lo.to_array();
    let extent = (hi - lo).to_array();
    let rows = atoms
        .positions
        .iter()
        .zip(&atoms.species)
        .zip(&atoms.flags)
        .map(|((&p, &species), &flags)| {
            let q = |i: usize| {
                if extent[i] == 0. {
                    0
                } else {
                    ((p[i] - origin[i]) / extent[i] * 65535.)
                        .round()
                        .clamp(0., 65535.) as u32
                }
            };
            [
                q(0) | q(1) << 16,
                q(2) | u32::from(species) << 16 | u32::from(flags) << 24,
            ]
        })
        .collect();
    AtomCloud {
        rows,
        origin,
        extent,
        positioned,
        selected: 0..0,
    }
}

fn camera(cloud: &AtomCloud, theta: f32) -> OrthoCamera {
    let size = Vec3::from_array(cloud.extent);
    let centre = Vec3::from_array(cloud.origin) + size * 0.5;
    let reach = size.length() * 0.5 + 0.6;
    let orient = Quat::from_axis_angle(Vec3::Y, theta);
    OrthoCamera {
        centre: centre.as_dvec3() + orient.rotate(Vec3::Z).as_dvec3() * (2. * reach as f64),
        orient,
        half: [2. * reach, reach],
        depth: [0.05, 4. * reach],
    }
}

fn pick(cloud: &AtomCloud, theta: f32, at: [f32; 2]) -> Option<usize> {
    let cam = camera(cloud, theta);
    let [right, down, forward] = cam.view_rows();
    let [x, y] = at.map(|v| v * 2. - 1.);
    let origin = cam.centre + (right * (x * cam.half[0]) + down * (y * cam.half[1])).as_dvec3();
    cloud
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, &[a, b])| {
            if b >> 31 != 0 {
                return None;
            }
            let radius = atom_radius((b >> 16) as u8);
            let q = [a & 65535, a >> 16, b & 65535];
            let p = DVec3::from_array(std::array::from_fn(|i| {
                f64::from(cloud.origin[i]) + f64::from(q[i] as f32 / 65535. * cloud.extent[i])
            }));
            let rel = (p - origin).as_vec3();
            let h = radius * radius - rel.dot(right).powi(2) - rel.dot(down).powi(2);
            (h >= 0.).then(|| (rel.dot(forward) - h.sqrt(), i))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, i)| i)
}

#[derive(Clone)]
struct Orbit {
    frame: Signal<(f32, Option<Instant>)>,
    start: Instant,
    base: f32,
    count: Arc<AtomicU64>,
    timer: Rc<Cell<Option<TimerId>>>,
    result: Signal<String>,
}

impl Orbit {
    fn next(self, w: &mut World, n: u32) {
        self.timer.set(None);
        if n == FRAMES {
            let sent = self.count.load(Ordering::Acquire);
            w.set(
                self.result,
                format!(
                    "{sent} of {FRAMES} frames submitted on time · {} missed",
                    FRAMES as u64 - sent
                ),
            );
            return;
        }
        let deadline = self.start + PERIOD * (n + 1);
        let theta = self.base + std::f32::consts::TAU * (n + 1) as f32 / FRAMES as f32;
        w.set(self.frame, (theta, Some(deadline)));
        let timer = self.timer.clone();
        let delay = deadline
            .saturating_duration_since(Instant::now())
            .as_nanos() as u64;
        timer.set(Some(w.after(delay.max(1), move |w| self.next(w, n + 1))));
    }
}

/// The data callback is tracked; orbiting changes only a camera block.
pub(crate) fn show(
    w: &mut World,
    parent: NodeIdx,
    data: impl Fn(&mut World) -> Option<(AtomCloud, Range<u32>)> + 'static,
    select: impl Fn(&mut World, usize) + 'static,
) {
    let node = w.scale_layer(parent, SIZE);
    w.semantics(
        node,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Image,
            name: Some("Atomic structure in Å".into()),
            ..Default::default()
        },
    );
    let frame = w.signal((0f32, None::<Instant>));
    let result = w.signal(String::new());
    let timer = Rc::new(Cell::new(None::<TimerId>));
    let count = Arc::new(AtomicU64::new(0));
    let last = Rc::new(std::cell::RefCell::new(None));
    let shown = last.clone();
    let timing = count.clone();
    let summary = look::label(w, parent, look::SMALL, look::MUTED, "");
    w.effect(move |w| {
        let (theta, deadline) = w.get(frame);
        let Some((mut atoms, range)) = data(w) else {
            return;
        };
        atoms.selected = range;
        let cam = camera(&atoms, theta);
        let (cell, off) = cam.split();
        let line = format!(
            "{} visible sites · {} missing positions · 8 bytes per site · 6 indices per atom",
            atoms.positioned,
            atoms.rows.len().saturating_sub(atoms.positioned as usize)
        );
        w.set_text(summary, line.into());
        *shown.borrow_mut() = Some((atoms.clone(), theta));
        let view = Arc::new(ScaleView {
            root: 0,
            metres_per_unit: 1e-10,
            size: SIZE,
            cell,
            off,
            projection: cam.rel_to_clip(),
            near: cam.depth[0],
            instances: Arc::default(),
            tiles: Arc::default(),
            atoms: Some(atoms),
        });
        let timing = deadline.map(|deadline| {
            Arc::new(ScaleDeadline {
                run: None,
                deadline,
                on_time: timing.clone(),
                counted: AtomicBool::new(false),
            })
        });
        w.update_timed_scale_view(node, view, timing);
    });
    w.on_scale_pick(node, move |w, at| {
        let found = last.borrow().as_ref().and_then(|(a, t)| pick(a, *t, at));
        if let Some(i) = found {
            select(w, i);
        }
    });
    let buttons = look::wrap_row(w, parent);
    let cleanup = timer.clone();
    w.on_cleanup(move |w| {
        if let Some(id) = cleanup.take() {
            w.cancel_timer(id);
        }
    });
    let t = timer.clone();
    look::button(w, buttons, "Rotate structure", move |w| {
        if let Some(id) = t.take() {
            w.cancel_timer(id);
        }
        let angle = w.peek(frame).unwrap_or_default().0;
        w.set(frame, (angle + std::f32::consts::PI / 6., None));
    });
    look::button(w, buttons, "Orbit at 60 Hz", move |w| {
        if let Some(id) = timer.take() {
            w.cancel_timer(id);
        }
        count.store(0, Ordering::Release);
        w.set(result, "Orbiting…".into());
        Orbit {
            frame,
            base: w.peek(frame).unwrap_or_default().0,
            start: Instant::now(),
            count: count.clone(),
            timer: timer.clone(),
            result,
        }
        .next(w, 0);
    });
    look::status(w, parent, "Atom orbit", move |w| Arc::from(w.get(result)));
}
