//! An admitted B12 study of named regions. Every plotted point is a returned
//! source node. The viewer never starts a solver merely by opening a result.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{Dir, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, MIB, Outcome, Request,
    Requirement, SealedBlob,
};
use lince_world::elasticity::{Case, PINNED, Setup, Solved, Tier};
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};
struct View {
    result: Solved,
    peak: Option<u64>,
}
#[derive(Default)]
pub struct Bench {
    setup: Setup,
    generation: u64,
    shown: Vec<View>,
    worker: Option<Arc<Cancel>>,
    status: String,
    section: u8,
}
fn worker(setup: &Setup, cancel: &Cancel) -> Result<View, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(dir.path()).map_err(|e| e.to_string())?;
    let limits = Limits {
        cores: 1,
        processes: 4,
        memory: 256 * MIB,
        wall: Duration::from_secs(90),
    };
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "b12-elasticity".into(),
        job: Job::Method {
            name: lince_laboratory::elasticity::METHOD.into(),
            input: 0,
            parameters: serde_json::to_vec(setup).map_err(|e| e.to_string())?,
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("b12-pinned-mesh", PINNED).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    let report = launcher.run(request, lease, cancel, &mut Discard);
    match report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => Ok(View {
            result: serde_json::from_slice(&answer).map_err(|e| e.to_string())?,
            peak: report.counters.worker_memory_peak,
        }),
        Outcome::Completed(JobResult::Failed(e)) => Err(e),
        e => Err(e.words()),
    }
}
impl Bench {
    fn invalidate(&mut self) {
        self.generation = self.generation.saturating_add(1);
        if let Some(c) = &self.worker {
            c.cancel()
        }
        self.status = "Parameters changed · previous results are stale".into();
    }
}
fn update(w: &mut World, s: Signal<u64>) {
    let v = w.get(s);
    w.set(s, v + 1);
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let state = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "Elastic part · B12");
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "{} r{} · region {} · support {} · load face {} · {:?} · {} mesh",
            state.setup.source,
            state.setup.revision,
            state.setup.material_region,
            state.setup.support,
            state.setup.loaded_face,
            state.setup.case,
            if state.setup.fine { "fine" } else { "coarse" }
        ),
    );
    let row = look::wrap_row(w, body);
    for a in [
        "Axial patch",
        "Cantilever",
        "Refine mesh",
        "Toggle root clamp",
        "Change source revision",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut s = b.borrow_mut();
            match a {
                "Axial patch" => s.setup.case = Case::AxialPatch,
                "Cantilever" => s.setup.case = Case::Cantilever,
                "Refine mesh" => s.setup.fine = !s.setup.fine,
                "Toggle root clamp" => {
                    s.setup.support = if s.setup.support == "root-x0" {
                        "free"
                    } else {
                        "root-x0"
                    }
                    .into()
                }
                _ => s.setup.revision = if s.setup.revision == 1 { 2 } else { 1 },
            };
            s.invalidate();
            update(w, changed);
        });
    }
    let e = look::field(
        w,
        body,
        "Young modulus (GPa)",
        &(state.setup.young_pa / 1e9).to_string(),
        20,
    );
    let nu = look::field(
        w,
        body,
        "Poisson ratio",
        &state.setup.poisson.to_string(),
        20,
    );
    let force = look::field(
        w,
        body,
        "End face force (N)",
        &state.setup.load_n.to_string(),
        20,
    );
    let row = look::wrap_row(w, body);
    for a in [
        "Solve bricks",
        "Solve pinned mesh",
        "Compare both tiers",
        "Refinement study",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            let mut s = b.borrow_mut();
            if s.worker.is_some() {
                return;
            }
            let params = (
                look::field_text(w, e).parse::<f64>(),
                look::field_text(w, nu).parse::<f64>(),
                look::field_text(w, force).parse::<f64>(),
            );
            let (Ok(modulus), Ok(ratio), Ok(load)) = params else {
                s.status = "Enter numeric material and load values".into();
                update(w, changed);
                return;
            };
            if s.setup.young_pa != modulus * 1e9
                || s.setup.poisson != ratio
                || s.setup.load_n != load
            {
                s.invalidate();
            }
            s.setup.young_pa = modulus * 1e9;
            s.setup.poisson = ratio;
            s.setup.load_n = load;
            let Ok(c) = Cancel::new() else {
                s.status = "Cannot create worker cancellation handle".into();
                update(w, changed);
                return;
            };
            let c = Arc::new(c);
            s.worker = Some(c.clone());
            s.status = "Solving in bounded worker".into();
            let generation = s.generation;
            let template = s.setup.clone();
            let reply = b.clone();
            crate::study_waiter::wait(
                w,
                move || {
                    let single = template.fine;
                    let jobs: Vec<_> = match a {
                        "Solve bricks" => vec![(Tier::Bricks, single)],
                        "Solve pinned mesh" => vec![(Tier::Reference, single)],
                        "Refinement study" => vec![
                            (Tier::Bricks, false),
                            (Tier::Bricks, true),
                            (Tier::Reference, false),
                            (Tier::Reference, true),
                        ],
                        _ => vec![(Tier::Bricks, single), (Tier::Reference, single)],
                    };
                    jobs.into_iter()
                        .map(|(tier, fine)| {
                            if c.is_cancelled() {
                                return Err("Cancelled".into());
                            }
                            worker(
                                &Setup {
                                    tier,
                                    fine,
                                    ..template.clone()
                                },
                                &c,
                            )
                        })
                        .collect::<Result<Vec<_>, String>>()
                },
                move |w, result| {
                    let mut s = reply.borrow_mut();
                    s.worker = None;
                    if s.generation != generation {
                        s.status = "Stale result discarded".into()
                    } else {
                        match result {
                            Ok(v) => {
                                s.status = if v.iter().all(|r| r.result.passed()) {
                                    "Within 1% reference tolerance"
                                } else {
                                    "Reference tolerance exceeded"
                                }
                                .into();
                                s.shown = v;
                            }
                            Err(e) => s.status = e,
                        }
                    }
                    update(w, changed);
                },
            );
            update(w, changed);
        });
    }
    let cancel = b.clone();
    look::button(w, row, "Cancel elastic study", move |w| {
        let mut s = cancel.borrow_mut();
        if let Some(c) = &s.worker {
            c.cancel();
            s.generation = s.generation.saturating_add(1);
            s.status = "Cancelling study".into();
        }
        update(w, changed);
    });
    look::paragraph(w, body, look::BODY, look::INK, &state.status);
    let switch = b.clone();
    look::button(w, body, "Next source section", move |w| {
        let mut s = switch.borrow_mut();
        s.section = (s.section + 1) % 5;
        update(w, changed);
    });
    for v in &state.shown {
        let r = &v.result;
        if r.setup.revision != state.setup.revision
            || r.setup.support != state.setup.support
            || r.setup.case != state.setup.case
            || r.setup.young_pa != state.setup.young_pa
            || r.setup.poisson != state.setup.poisson
            || r.setup.load_n != state.setup.load_n
        {
            look::label(
                w,
                body,
                look::SMALL,
                look::INK,
                "Earlier setup · stale result",
            );
        }
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{:?} · source r{} · {} · {:?} cells · {} free DOFs · {} iterations · {} µs · workspace estimate {} B · process peak {:?} B",
                r.setup.tier,
                r.setup.revision,
                r.solver,
                r.mesh,
                r.free_dofs,
                r.iterations,
                r.elapsed_us,
                r.workspace_bytes,
                v.peak
            ),
        );
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Tip {:.6e} m (reference {:.6e}, error {:.3}%) · σxx {:.6e} Pa (reference {:.6e}, error {:.3e}%) · root reaction {:.6e} N · residual {:.3e} · energy {:.6e} J",
                r.tip_m,
                r.reference_m,
                r.error * 100.,
                r.stress_pa,
                r.stress_reference_pa,
                r.stress_error * 100.,
                r.reaction_n,
                r.residual,
                r.energy_j
            ),
        );
        if let Some(target) = r.shear_inclusive_tip_m() {
            let error = (r.tip_m / target - 1.).abs() * 100.;
            look::paragraph(
                w,
                body,
                look::BODY,
                look::INK,
                &format!(
                    "The 1% check uses bending alone. Including shear (Timoshenko, κ = 5/6) gives {target:.6e} m · tip error {error:.4}%."
                ),
            );
        }
        let [nx, ny, nz] = r.mesh;
        let x = (state.section as usize) * nx / 4;
        let node = x + (nx + 1) * (ny / 2 + (ny + 1) * (nz / 2));
        let cell = x.min(nx - 1) + nx * (ny / 2 + ny * (nz - 1));
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} r{} · node {} at {:?} m → {:?} m · solid cell {} at {:?} m · [xx, yy, zz, xy, yz, xz] {:?} Pa",
                r.setup.source,
                r.setup.revision,
                node,
                r.coordinate_m(node, false),
                r.displacement_m[node],
                cell,
                r.coordinate_m(cell, true),
                r.cell_stress_pa[cell]
            ),
        );
        plot(w, body, r);
    }
}
fn plot(w: &mut World, body: NodeIdx, r: &Solved) {
    let axis = if r.setup.case == Case::AxialPatch {
        0
    } else {
        2
    };
    let max = r
        .displacement_m
        .iter()
        .map(|u| u[axis].abs())
        .fold(0., f64::max);
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        &format!("Centreline · horizontal 0–160 mm · vertical 35 px = {max:.4e} m displacement"),
    );
    let chart = w.node(
        body,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            size: [Sizing::Fixed(340.), Sizing::Fixed(86.)],
            ..LayoutStyle::default()
        },
        Visual::NONE,
    );
    let [nx, ny, nz] = r.mesh;
    for x in 0..=nx {
        let i = x + (nx + 1) * (ny / 2 + (ny + 1) * (nz / 2));
        let dy = if max > 0. {
            r.displacement_m[i][axis] / max
        } else {
            0.
        };
        w.node(
            chart,
            NodeKind::Box,
            LayoutStyle {
                size: [Sizing::Fixed(4.), Sizing::Fixed(4.)],
                free_pos: [3. + 330. * x as f32 / nx as f32, 40. - 35. * dy as f32],
                ..LayoutStyle::default()
            },
            Visual {
                fill: look::ACCENT,
                ..Visual::NONE
            },
        );
    }
}
