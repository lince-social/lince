//! One reversible candidate per native owner, shared by the content controls
//! and desktop supervisor. Design and motion settle in the same private copy.
use super::{Arc, AtomicBool, Bench, Ordering, Path, Pid, Value, control, json};
use lince_journal::model::ModelStore;
use lince_laboratory::geist::{
    Digest,
    control::{
        Command, Deployment, Feature, Schema,
        scene::{Scene, motion::Settings, verify::Requirement},
        store::{self, Snapshot},
        trial,
        worker::{self, ResultData, Task},
    },
    digest, short,
};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Input {
    pub selection: String,
    pub settings: Settings,
    pub edits: Vec<Command>,
    pub simulate: bool,
    pub drive: Vec<Command>,
    #[serde(default = "period")]
    pub period_ns: u64,
    #[serde(default = "horizon")]
    pub periods: u32,
    pub installed: bool,
    pub deployment: Option<Box<Deployment>>,
    pub candidate: Option<String>,
    pub requirements: Vec<Requirement>,
}
fn period() -> u64 {
    20_000_000
}
fn horizon() -> u32 {
    100
}

impl Input {
    pub(super) fn example() -> Self {
        Self {
            selection: "*".into(),
            period_ns: period(),
            periods: horizon(),
            ..Self::default()
        }
    }
    pub(super) fn parse(args: &Value, selection: &str) -> Result<Self, String> {
        let mut req: Self = serde_json::from_value(if args.is_null() {
            json!({})
        } else {
            args.clone()
        })
        .map_err(|e| e.to_string())?;
        if req.selection.is_empty() {
            req.selection = selection.into();
        }
        if req.selection.len() > 8192 || req.edits.len() > 4096 || req.drive.len() > 4096 {
            return Err("The bench request exceeds the selection budget".into());
        }
        Ok(req)
    }
    pub(super) fn check(&self) -> Result<(), String> {
        if self.candidate.is_some()
            || self
                .edits
                .windows(2)
                .chain(self.drive.windows(2))
                .any(|w| w[0].port >= w[1].port)
        {
            return Err(
                "Supply unique commands in ascending port order to create a fresh candidate".into(),
            );
        }
        let sources = [
            !self.drive.is_empty(),
            self.installed,
            self.deployment.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count();
        if self.simulate {
            if sources > 1
                || !(1..=10000).contains(&self.periods)
                || !(1..=1_000_000_000).contains(&self.period_ns)
            {
                return Err(
                    "Choose one drive, a positive period up to a second, and 1 to 10000 decisions"
                        .into(),
                );
            }
        } else if sources != 0 || self.edits.is_empty() {
            return Err("Supply design edits or enable simulation".into());
        }
        Ok(())
    }
}

pub(in crate::driver::bench_castle) struct Proposal {
    pub(super) id: String,
    pub(super) scene: Scene,
    evidence: Digest,
    steps: u64,
    installed: Option<(Schema, String, Digest)>,
    requirements: Vec<Requirement>,
    cancelled: Arc<AtomicBool>,
}
impl Proposal {
    pub(super) fn current(&self, store: &ModelStore) -> bool {
        !self.cancelled.load(Ordering::Acquire) && self.scene.current(store)
    }
    pub(in crate::driver::bench_castle) fn view(&self, store: &ModelStore) -> Option<&Scene> {
        self.current(store).then_some(&self.scene)
    }
}

pub(super) fn select<B: Bench>(store: &ModelStore, input: &Input) -> Result<Scene, String> {
    let catalog = control::catalog(store.document())?;
    let selected = control::resolve(&catalog, std::slice::from_ref(&input.selection))?;
    Ok(Scene::new(store, &selected)?.constrained(B::validate_model))
}

pub(super) fn read<B: Bench>(
    store: &ModelStore,
    input: Input,
    guard: Value,
) -> Result<Value, String> {
    let catalog = control::catalog(store.document())?;
    let selected = control::resolve(&catalog, std::slice::from_ref(&input.selection))?;
    let mut scene = Scene::new(store, &selected)?.constrained(B::validate_model);
    if !input.edits.is_empty() {
        scene.apply(&input.edits)?;
    }
    let physical = scene
        .physical(input.settings)
        .and_then(|plant| plant.project(input.period_ns, input.periods));
    let (project, error) = match physical {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e)),
    };
    let verification = scene.verify(&input.requirements)?;
    let parts = catalog
        .iter()
        .enumerate()
        .take(256)
        .map(|(i, (_, name))| json!({"index":i+1,"name":name}))
        .collect::<Vec<_>>();
    Ok(
        json!({"guard":guard,"parts":parts,"part_count":catalog.len(),"scene":Snapshot::capture(&scene)?,
        "project":project,"physical_error":error,"verification":verification}),
    )
}

pub(super) fn prepare<B: Bench>(
    host: &mut control::Host,
    store: &ModelStore,
    dir: &Path,
    input: Input,
    socket: &str,
    cancelled: Arc<AtomicBool>,
    stop: &dyn Fn() -> bool,
) -> Result<(String, Value), String> {
    input.check()?;
    let _admission = input
        .deployment
        .is_none()
        .then(lince_laboratory::geist::worker::admission::preview)
        .transpose()?;
    if stop() {
        return Err("Preview cancelled".into());
    }
    let mut scene = select::<B>(store, &input)?;
    let before = scene.targets().to_vec();
    if !input.edits.is_empty() {
        scene.apply(&input.edits)?;
    }
    let mut installed = None;
    let mut result = None;
    let mut source = None;
    let mut text = String::new();
    let steps = if input.simulate {
        let plant = scene.physical(input.settings.clone())?;
        let mut project = plant.project(input.period_ns, input.periods)?;
        let schema = project.snapshot()?.schema;
        source = Some(plant.digest()?);
        let comparison = if input.installed {
            let d = store::attached(&control::laboratory(dir)?, &schema)?;
            if d.binding().period_ns != input.period_ns {
                return Err(format!(
                    "Set the installed decision period to {} ns",
                    d.binding().period_ns
                ));
            }
            project.rebind(d.binding().clone())?;
            let id = d.identity(socket)?;
            installed = Some((schema, socket.to_owned(), id));
            trial::installed(&project.problem, &d, socket, stop)?
        } else if let Some(d) = &input.deployment {
            if schema != d.schema || d.binding.period_ns != input.period_ns {
                return Err("Deployment selection or decision period changed".into());
            }
            project.rebind(d.binding.clone())?;
            // Uninstalled model bytes never execute inside the owner.
            let answer = worker::supervised(Task::Compare(project.problem, d.model.clone()), stop)?;
            let ResultData::Comparison(trace) = answer.result else {
                return Err("The worker returned a different artifact".into());
            };
            trace
        } else {
            trial::constant(&project.problem, &input.drive, stop)?
        };
        let last = comparison.frames.last().ok_or("Missing final state")?;
        let readback = scene.settle_motion_with_evidence(&plant, &last.state)?;
        let stats = comparison
            .motion
            .as_ref()
            .ok_or("Missing motion evidence")?;
        text = format!(
            " · {} steps · {} entries · {} exits · {} swept · {} masked · {} bounded · {:.6} J absolute work · {:.6} J from field",
            stats.steps,
            stats.entries,
            stats.exits,
            stats.swept_visits,
            stats.masked,
            stats.bounded,
            stats.absolute_work_j,
            stats.field_work_j
        );
        if let Some(graph) = &stats.linkage {
            text.push_str(&format!(
                " · {} contact steps · {:.6} N·s normal impulse · {} → {} freedoms",
                graph.contacts, graph.normal_impulse_ns, graph.initial_freedom, graph.final_freedom
            ));
            if graph.singular {
                text.push_str(" · singular or locked linkage");
            }
            for h in graph.joints.iter().take(6) {
                text.push_str(&format!(
                    " · {} peak {:.6} N · {:.6} N·m · gap {:.3e} m",
                    h.name, h.peak_force_n, h.peak_moment_nm, h.peak_gap_m
                ));
            }
        }
        let mut trace = json!({"motion":stats,"ordinary_motion":comparison.ordinary_motion,
            "score":comparison.score,"ordinary":comparison.ordinary,"last":last,"applied":comparison.applied});
        if !readback.fields.is_empty() || !readback.bodies.is_empty() {
            for change in readback.redesigns.iter().take(4) {
                let outcome = if change.applied {
                    "applied"
                } else {
                    "not applied"
                };
                text.push_str(&format!(
                    " · role {} redesign at {} ns {} · {:.6} J exchanged",
                    change.selection, change.at_ns, outcome, change.exchange_j
                ));
            }
            for body in readback.bodies.iter().take(4) {
                text.push_str(&format!(
                    " · role {} mass {:.6} kg",
                    body.selection, body.mass_kg
                ));
                if let Some(inertia) = body.inertia_kg_m2 {
                    text.push_str(&format!(" · inertia {inertia:.6} kg·m²"));
                }
                if let Some(inertia) = body.principal_inertia_kg_m2 {
                    text.push_str(&format!(" · principal moments {inertia:.6?} kg·m²"));
                }
                if let Some(half) = body.contact_half_m {
                    text.push_str(&format!(" · contact half lengths {half:.6?} m"));
                }
            }
            for field in readback.fields.iter().take(4) {
                let active = if field.active {
                    "active in"
                } else {
                    "inactive in"
                };
                text.push_str(&format!(
                    " · role {} {} {} · {} entries",
                    field.selection, active, field.field, field.generation
                ));
            }
            for force in readback.forces.iter().take(4) {
                text.push_str(&format!(
                    " · role {} final force sum {:.4?} N · applied {:.4?} N",
                    force.selection, force.sum_n, force.resultant_n
                ));
            }
            if readback.redesigns.len() > 4
                || readback.bodies.len() > 4
                || readback.fields.len() > 4
                || readback.forces.len() > 4
            {
                text.push_str(" · Showing the first four readings per group");
            }
            trace["readback"] = json!(readback);
        }
        result = Some(trace);
        stats.steps
    } else {
        1
    };
    let changes = before
        .iter()
        .zip(scene.targets())
        .enumerate()
        .filter_map(|(port, (&a, &b))| (a != b).then_some(Command { port, value: b }))
        .collect::<Vec<_>>();
    let verification = scene.verify(&input.requirements)?;
    for (i, w) in verification.checks.iter().take(4).enumerate() {
        text.push_str(&format!(
            " · check #{i} {:.7} {} {}",
            w.value,
            w.unit,
            if w.accepted { "passed" } else { "failed" }
        ));
        if let Some(observed) = w.loaded_motion.and_then(|motion| motion.observed) {
            text.push_str(&format!(
                " · loaded shoulder at 100 ms {:.6} rad · {:.6} rad/s",
                observed.angle, observed.rate
            ));
        }
    }
    if !verification.accepted() {
        text.push_str(" · Outside the required limits. Keeping is blocked.");
    }
    let evidence = digest(
        &serde_json::to_vec(&(
            source,
            &input,
            installed.as_ref().map(|x| x.2),
            &result,
            &changes,
            &verification,
        ))
        .map_err(|e| e.to_string())?,
    );
    let id = Pid::generate().ulid();
    let mut status = format!(
        "Private candidate {} · {} changed channels{text}",
        short(evidence),
        changes.len()
    );
    for c in changes.iter().take(5) {
        let ch = &scene.channels().outputs[c.port];
        status.push_str(&format!(" · {} = {:.8} {}", ch.name, c.value, ch.unit));
    }
    if changes.len() > 5 {
        status.push_str(" · Inspect scene channels for all values");
    }
    let outcome = json!({"candidate":id,"evidence":evidence,"changes":changes,"comparison":result,"verification":verification,"admissible":verification.accepted()});
    if stop() {
        return Err("Preview cancelled".into());
    }
    host.reset();
    host.proposal = Some(Proposal {
        id,
        scene,
        evidence,
        steps,
        installed,
        cancelled,
        requirements: input.requirements,
    });
    Ok((status, outcome))
}

pub(super) fn keep(
    host: &control::Host,
    store: &mut ModelStore,
    dir: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<u64, String> {
    let p = host
        .proposal
        .as_ref()
        .filter(|p| p.current(store))
        .ok_or("Preview the current design first")?;
    if !p.scene.verify(&p.requirements)?.accepted() {
        return Err("The candidate failed an engineering check".into());
    }
    if let Some((schema, path, id)) = &p.installed
        && store::attached(&control::laboratory(dir)?, schema)?.identity(path)? != *id
    {
        return Err("The installed controller changed. Preview again.".into());
    }
    Ok(p.scene
        .keep(store, dir, p.evidence, p.steps, || {
            !stop() && !p.cancelled.load(Ordering::Acquire)
        })?
        .seq)
}
