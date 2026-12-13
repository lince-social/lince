//! A single Å frame per specimen, with packed coordinates prepared once.
//! Both the projection and pointer test use the quantised, submitted centres.
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    world::{TimerId, World},
};
use lince_controls::look;
use lince_specimen::{Atoms, macromolecule::MISSING_POSITION};
use lince_wire::scale::{AtomCloud, ScaleDeadline, ScaleOrbit, ScaleRun, ScaleView, atom_radius};
use lince_world::{
    camera::OrthoCamera,
    math::{DVec3, Quat, Vec3},
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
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
        submitted: Arc::default(),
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

fn angle(base: f32, n: u32) -> f32 {
    base + std::f32::consts::TAU * n as f32 / FRAMES as f32
}

fn picture(mut atoms: AtomCloud, theta: f32) -> Arc<ScaleView> {
    atoms.submitted = Arc::default();
    let cam = camera(&atoms, theta);
    let (cell, off) = cam.split();
    Arc::new(ScaleView {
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
    })
}

/// Prepare only camera blocks and fresh receipts. The million packed rows
/// stay in a single allocation for the entire orbit.
fn sequence(view: &ScaleView, base: f32, start: Instant) -> Arc<ScaleRun> {
    let cameras = (1..=FRAMES)
        .map(|n| {
            let mut view = view.clone();
            let atoms = view.atoms.as_mut().expect("atom layer");
            atoms.submitted = Arc::default();
            let cam = camera(atoms, angle(base, n));
            (view.cell, view.off) = cam.split();
            view.projection = cam.rel_to_clip();
            Arc::new(view)
        })
        .collect();
    Arc::new(ScaleRun {
        frames: FRAMES,
        budget_ns: PERIOD.as_nanos() as u64,
        orbit: Some(ScaleOrbit {
            start,
            cameras,
            current: Default::default(),
            cancelled: Default::default(),
        }),
        ..Default::default()
    })
}

struct Orbit {
    base: f32,
    run: Arc<ScaleRun>,
    timer: TimerId,
}

impl Orbit {
    fn angle(&self) -> f32 {
        let current = self
            .run
            .orbit
            .as_ref()
            .unwrap()
            .current
            .load(Ordering::Acquire);
        angle(self.base, current)
    }

    fn cancel(self, w: &mut World) {
        self.run
            .orbit
            .as_ref()
            .unwrap()
            .cancelled
            .store(true, Ordering::Release);
        w.cancel_timer(self.timer);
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
    let frame = w.signal(0f32);
    let result = w.signal(String::new());
    let measurement = w.signal(String::new());
    let active = Rc::new(RefCell::new(None::<Orbit>));
    let last = Rc::new(RefCell::new(None));
    let shown = last.clone();
    let changing = active.clone();
    let summary = look::label(w, parent, look::SMALL, look::MUTED, "");
    w.effect(move |w| {
        let theta = w.get(frame);
        if let Some(orbit) = changing.borrow_mut().take() {
            orbit.cancel(w);
            w.set(result, String::new());
        }
        w.set(measurement, String::new());
        *shown.borrow_mut() = None;
        let Some((mut atoms, range)) = data(w) else {
            w.set_text(summary, "".into());
            return;
        };
        atoms.selected = range;
        let line = format!(
            "{} positioned sites · {} missing positions · 8 bytes per site · 6 indices per atom",
            atoms.positioned,
            atoms.rows.len().saturating_sub(atoms.positioned as usize)
        );
        w.set_text(summary, line.into());
        let view = picture(atoms, theta);
        *shown.borrow_mut() = Some((view.clone(), theta));
        w.update_scale_view(node, view);
    });
    let current = last.clone();
    let playing = active.clone();
    w.on_scale_pick(node, move |w, at| {
        let Some((view, theta)) = current.borrow().clone() else {
            return;
        };
        let theta = playing.borrow().as_ref().map_or(theta, Orbit::angle);
        if let Some(i) = view.atoms.as_ref().and_then(|a| pick(a, theta, at)) {
            // Freeze the orientation used for the hit when selecting a residue.
            w.set_always(frame, theta);
            select(w, i);
        }
    });
    let buttons = look::wrap_row(w, parent);
    let pending = Rc::new(Cell::new(None));
    let job = pending.clone();
    w.on_cleanup(move |w| {
        if let Some(id) = job.take() {
            w.cancel_job(id);
        }
    });
    let orbit = active.clone();
    let source = last.clone();
    look::button(w, buttons, "Count visible atoms", move |w| {
        if orbit.borrow().is_some() || pending.get().is_some() {
            return;
        }
        let Some((view, _)) = last.borrow().clone() else {
            return;
        };
        let snapshot = view.clone();
        let current = last.clone();
        let done = pending.clone();
        w.set(measurement, "Measuring pixel coverage…".into());
        pending.set(Some(w.job(
            move || lince_world::scale::atom_visibility::measure(&snapshot),
            move |w, result| {
                done.set(None);
                if !current.borrow().as_ref().is_some_and(|(latest,_)| Arc::ptr_eq(latest,&view)) {
                    return;
                }
                let line = match result {
                    Ok(v) => format!(
                        "Frame {} · {} visible atoms in {} pixels · {} occluded · {} clipped · {} below pixel coverage · {} × {} depth estimate",
                        v.serial, v.visible, v.pixels, v.occluded, v.clipped, v.unsampled, view.size[0], view.size[1]
                    ),
                    Err(why) => why.into(),
                };
                w.set(measurement, line);
            },
        )));
    });
    let cleanup = active.clone();
    w.on_cleanup(move |w| {
        if let Some(orbit) = cleanup.borrow_mut().take() {
            orbit.cancel(w);
        }
    });
    let rotating = active.clone();
    let current = source.clone();
    look::button(w, buttons, "Rotate structure", move |w| {
        let Some((_, theta)) = current.borrow().clone() else {
            return;
        };
        let theta = rotating.borrow().as_ref().map_or(theta, Orbit::angle);
        w.set_always(frame, theta + std::f32::consts::PI / 6.);
    });
    look::button(w, buttons, "Orbit at 60 Hz", move |w| {
        let Some((view, mut base)) = source.borrow().clone() else {
            return;
        };
        if let Some(previous) = active.borrow_mut().take() {
            base = previous.angle();
            previous.cancel(w);
        }
        w.set(result, "Orbiting…".into());
        w.set(measurement, String::new());
        let start = Instant::now();
        let run = sequence(&view, base, start);
        let orbit = run.orbit.as_ref().unwrap();
        let timing = Arc::new(ScaleDeadline {
            run: Some(run.clone()),
            deadline: start + PERIOD,
            on_time: Default::default(),
            counted: Default::default(),
        });
        w.update_timed_scale_view(node, orbit.cameras[0].clone(), Some(timing.clone()));
        // Visibility jobs are disabled until the end and require this exact
        // camera's submission receipt. Picks use the most recent submission.
        *source.borrow_mut() = Some((orbit.cameras.last().unwrap().clone(), angle(base, FRAMES)));

        // Only the final status needs a Content wake. No camera is produced
        // by a timer and the start time includes sequence preparation.
        let done = active.clone();
        let delay = (start + PERIOD * FRAMES).saturating_duration_since(Instant::now());
        let timer = w.after(delay.as_nanos() as u64, move |w| {
            let mut active = done.borrow_mut();
            if !active
                .as_ref()
                .is_some_and(|o| Arc::ptr_eq(&o.run, timing.run.as_ref().unwrap()))
            {
                return;
            }
            active.take();
            drop(active);
            let sent = timing.on_time.load(Ordering::Acquire);
            w.set(
                result,
                format!(
                    "{sent} of {FRAMES} frames submitted on time · {} missed",
                    u64::from(FRAMES) - sent
                ),
            );
        });
        *active.borrow_mut() = Some(Orbit { base, run, timer });
    });
    look::status(w, parent, "Atom orbit", move |w| Arc::from(w.get(result)));
    look::status(w, parent, "Atom visibility", move |w| {
        Arc::from(w.get(measurement))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_specimen::mol::{self, AtomId, BondId};

    #[test]
    fn orbit_keeps_one_cloud_and_a_receipt_per_camera() {
        let records = mol::read_sdf(super::super::FIXTURE).unwrap();
        let m = mol::select_conformer(&records, "example").unwrap();
        let base = 0.25;
        let view = picture(pack(m.atoms()), base);
        let atoms = view.atoms.as_ref().unwrap();
        let run = sequence(&view, base, Instant::now());
        let orbit = run.orbit.as_ref().unwrap();
        assert_eq!(run.frames, 360);
        assert_eq!(run.budget_ns, 16_666_667);
        assert_eq!(orbit.cameras.len(), 360);
        for (i, frame) in orbit.cameras.iter().enumerate() {
            let cloud = frame.atoms.as_ref().unwrap();
            assert!(Arc::ptr_eq(&cloud.rows, &atoms.rows));
            assert!(cloud.submitted.set(i as u64 + 1).is_ok());
            let cam = camera(atoms, angle(base, i as u32 + 1));
            assert_eq!((frame.cell, frame.off), cam.split());
            assert_eq!(frame.projection, cam.rel_to_clip());
        }
        assert!(atoms.submitted.get().is_none());
    }

    #[test]
    fn v2000_disc_edges_and_picks_follow_identities_across_edits_and_reordering() {
        let records = mol::read_sdf(super::super::FIXTURE).unwrap();
        let mut m = mol::select_conformer(&records, "example").unwrap().clone();
        let start = pack(m.atoms());
        m.set_bond_order(BondId::between(AtomId(0), AtomId(1)), 2)
            .unwrap();
        let text = super::super::reordered(&super::super::export(&m.source).unwrap());
        let reopened = mol::read_mol(&text).unwrap();
        let mapping = m.match_reordered(&reopened).unwrap();
        let after = pack(reopened.atoms());
        let cam = camera(&start, 0.);
        let pitch = 2. * cam.half[1] / SIZE[1] as f32;
        for (i, &species) in m.atoms().species.iter().enumerate() {
            let centre = m.atoms().positions[i][0];
            let radius = atom_radius(species) / pitch;
            let pick_at = |cloud: &AtomCloud, dx: f32| {
                let x = (centre - cam.centre.x as f32 + pitch * dx) / (2. * cam.half[0]);
                pick(cloud, 0., [0.5 + x, 0.5])
            };
            for sign in [-1., 1.] {
                let inner = sign * (radius - 2.);
                let outer = sign * (radius + 2.);
                assert_eq!(pick_at(&start, inner), Some(i));
                assert_eq!(pick_at(&after, inner), Some(mapping[i].0));
                assert_eq!(pick_at(&after, outer), None);
            }
            assert_eq!(start.rows[i], after.rows[mapping[i].0]);
        }
    }
}
