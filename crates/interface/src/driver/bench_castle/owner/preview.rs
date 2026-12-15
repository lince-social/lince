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
use super::super::playback::{Clip, Load, Track};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pins {
    scene: String,
    motion: Option<String>,
}

fn pin(schema: &Schema) -> Result<String, String> {
    nucleus::json::sha256_hex(&(schema.identity.as_str(), schema.revision)).map_err(|e| e.to_string())
}

fn physical_pin(schema: &Schema, settings: &Settings) -> Result<String, String> {
    // Ordinary coordinates evolve between decisions, while a different
    // physical prescription must be offered to the author again.
    nucleus::json::sha256_hex(&(schema.identity.as_str(),schema.revision,settings)).map_err(|e| e.to_string())
}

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<Pins>,
    /// Recovered from the current owner after Check. Never supplied by a
    /// serialized request or accepted from a remote controller.
    #[serde(skip)]
    pub authorized_installation: Option<Digest>,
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
    pub(super) fn check_motion(&self) -> Result<(), String> {
        self.check()?;
        if !self.simulate || self.settings.program.cues.is_empty()
            || !self.edits.is_empty() || !self.drive.is_empty()
            || !self.settings.redesigns.is_empty() || self.deployment.is_some() || self.installed
            || self.settings.program.end_ns()? > self.period_ns * u64::from(self.periods)
        {
            return Err("Choose a motion program, with enough time to complete it and no other writers".into());
        }
        Ok(())
    }
    fn require_motion(&self, schema: &Schema) -> Result<(), String> {
        if let Some(wanted) = self.pin.as_ref().and_then(|p| p.motion.as_ref())
            && *wanted != physical_pin(schema,&self.settings)? {
            return Err("The mechanical ports changed. Inspect the selection again".into());
        }
        Ok(())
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
            if sources > 1 || sources > 0 && !self.settings.program.cues.is_empty()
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
    pub(in crate::driver::bench_castle) clip: Option<super::super::playback::Clip>,
    evidence: Digest,
    steps: u64,
    installed: Option<(Schema, String, Digest)>,
    requirements: Vec<Requirement>,
    cancelled: Arc<AtomicBool>,
    pub(super) group: Option<Value>,
}
impl Proposal {
    pub(super) fn retired_by(&self, key: &str, set: &str) -> bool {
        self.group.as_ref().is_some_and(|guard| guard["subscription"] == key && guard["set"] != set)
    }
    pub(in crate::driver::bench_castle) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub(in crate::driver::bench_castle) fn revoked(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(super) fn playing(&self) -> bool {
        self.clip.as_ref().is_some_and(|clip| clip.playing.load(Ordering::Acquire))
    }
    pub(super) fn current(&self, store: &ModelStore) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && (self.scene.current(store) || self.scene.reads_current(store))
    }
    pub(in crate::driver::bench_castle) fn view(&self, store: &ModelStore) -> Option<&Scene> {
        self.current(store).then_some(&self.scene)
    }
}

pub(super) fn select<B: Bench>(store: &ModelStore, input: &Input) -> Result<Scene, String> {
    let catalog = control::catalog(store.document())?;
    let selected = control::resolve(&catalog, std::slice::from_ref(&input.selection))?;
    let scene = Scene::new(store, &selected)?.constrained(B::validate_model);
    if let Some(p) = &input.pin && p.scene != pin(scene.channels())? {
        return Err("The selected occurrences or editable ports changed".into());
    }
    Ok(scene)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

pub(super) fn browse(store: &ModelStore, args: &Value, guard: Value) -> Result<Value, String> {
    let c: Catalog = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
    let doc = store.document();
    let catalog = control::catalog(doc)?;
    let from = c.offset.min(catalog.len());
    let end = from.saturating_add(c.limit.unwrap_or(64).clamp(1, 256)).min(catalog.len());
    let rows = catalog[from..end].iter().enumerate().map(|(i, (at, name))| json!({
        "index":from + i + 1, "name":name, "target":format!("@{}",control::path(at)),
        "hidden":doc.hidden(at),
    })).collect::<Vec<_>>();
    Ok(json!({"guard":guard,"parts":rows,"part_count":catalog.len(),"next":(end<catalog.len()).then_some(end)}))
}

/// Resolve every requested port before returning the guard. Guarding a
/// candidate must neither execute a model nor reserve a worker lease.
pub(super) fn inspect<B: Bench>(store: &ModelStore, dir: &Path, input: &Input, guard:&mut Value)
    -> Result<Option<Digest>, String> {
    let mut scene = select::<B>(store, input)?;
    // Always derive the slot contract from the selected native channels.
    // Check and Apply construct it independently and include it in the
    // same guard as the owner, request digest and physical revision.
    for (i,command) in input.edits.iter().enumerate() {
        let channel=scene.channels().outputs.get(command.port).ok_or("Missing design port")?;
        guard["channels"][format!("/edits/{i}/value")]=json!(channel);
    }
    if !input.edits.is_empty() { scene.apply(&input.edits)?; }
    if !input.simulate { return Ok(None); }
    let plant = scene.physical(input.settings.clone())?;
    plant.project(input.period_ns, input.periods)?;
    let schema = plant.snapshot()?.schema;
    input.require_motion(&schema)?;
    for (i,c) in input.drive.iter().enumerate() {
        let channel=schema.outputs.get(c.port).ok_or("No actuator at that port")?;
        if !channel.accepts(c.value) {
            return Err("Drive port absent or value outside the physical offer".into());
        }
        guard["channels"][format!("/drive/{i}/value")]=json!(channel);
    }
    let program=&input.settings.program;
    if !program.drives.is_empty() {
        use lince_laboratory::geist::control::scene::motion::Operation;
        let axes=plant.axis_ports().into_iter().map(|p|((p.selection,p.axis),p))
            .collect::<std::collections::BTreeMap<_,_>>();
        for (i,cue) in program.cues.iter().enumerate() {
            if !matches!(cue.operation,Operation::Target{..}) { continue; }
            let motor=program.drives.get(&cue.selection).ok_or("Missing drive contract")?;
            let axis=axes.get(&(cue.selection,motor.axis)).ok_or("Missing drive axis")?;
            for (leaf,index) in [("position",axis.position),("velocity",axis.rate)] {
                let channel=schema.inputs.get(index).ok_or("Missing feedback channel")?;
                guard["channels"][format!("/settings/program/cues/{i}/operation/target/{leaf}")]=json!(channel);
            }
        }
    }
    if let Some(d) = &input.deployment {
        if schema != d.schema || d.binding.period_ns != input.period_ns {
            return Err("Deployment selection or decision period changed".into());
        }
        d.binding.validate(&schema)?;
    }
    if input.installed {
        let deployment = store::attached(&control::laboratory(dir)?, &schema)?;
        if deployment.binding().period_ns != input.period_ns {
            return Err("Choose the decision period of the installed controller".into());
        }
        return deployment.identity("").map(Some);
    }
    Ok(None)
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
    let scene_pin = pin(scene.channels())?;
    if let Some(p) = &input.pin && p.scene != scene_pin {
        return Err("The selected occurrences or editable ports changed".into());
    }
    let physical = scene.physical(input.settings.clone()).and_then(|plant| {
        let project = plant.project(input.period_ns, input.periods)?;
        Ok((project,plant.snapshot()?,plant.axis_ports()))
    });
    let (project, snapshot, axes, error) = match physical {
        Ok((p, s, ports)) => {
            input.require_motion(&s.schema)?;
            (Some(p), Some(s), ports, None)
        }
        Err(e) if input.pin.as_ref().is_some_and(|p| p.motion.is_some()) => return Err(e),
        Err(e) => (None, None, vec![], Some(e)),
    };
    let pins = Pins { scene:scene_pin, motion:snapshot.as_ref().map(|s|physical_pin(&s.schema,&input.settings)).transpose()? };
    let selection = scene.selections().enumerate().map(|(i,s)| {
        let at = &s.occurrence;
        let name = catalog.iter().find(|(o, _)| o == at).map(|(_,n)| n.as_str());
        let inputs = scene.selection_ports(i).collect::<Vec<_>>();
        let edits = inputs.iter().copied().filter(|&p| p < scene.channels().outputs.len()).collect::<Vec<_>>();
        let target = format!("{}@{}",if s.writable {""} else {"?"},control::path(at));
        let drives = axes.iter().filter(|a| a.selection==i).collect::<Vec<_>>();
        json!({"index":i,"name":name,"target":target,"writable":s.writable,
               "readings":inputs,"edits":edits,"axes":drives})
    }).collect::<Vec<_>>();
    let verification = scene.verify(&input.requirements)?;
    let parts = catalog
        .iter()
        .enumerate()
        .take(256)
        .map(|(i, (at, name))| json!({"index":i+1,"name":name,"target":format!("@{}",control::path(at))}))
        .collect::<Vec<_>>();
    Ok(
        json!({"guard":guard,"parts":parts,"part_count":catalog.len(),"scene":Snapshot::capture(&scene)?,
        "selection":selection,"pin":pins,"physical":snapshot,
        "project":project,"physical_error":error,"verification":verification}),
    )
}

fn playback(
    id: &str, scene: &Scene, input: &Input,
    plant: &lince_laboratory::geist::control::scene::motion::Plant,
    initial: &Snapshot, comparison: &trial::Comparison, cancelled: Arc<AtomicBool>,
    stop: &dyn Fn() -> bool,
) -> Result<Clip, String> {
    let start = initial.values.iter().copied().collect::<Option<Vec<_>>>()
        .ok_or("Missing initial motion state")?;
    let schema = &initial.schema;
    let mut ports = plant.axis_ports();
    let first = input.settings.program.cues.first().map(|c| c.selection);
    // Prefer the first authored cue, then a commanded axis. A passive
    // preview still shows motion on the first eligible occurrence.
    ports.sort_by_key(|p| {
        let drive = input.settings.program.drives.get(&p.selection);
        let primary = first == Some(p.selection) && drive.is_none_or(|d| d.axis == p.axis);
        let applied = comparison.frames.iter().any(|f| [p.effort,p.impulse].iter()
            .any(|&port| f.action.get(port).is_some_and(|v| *v != 0.)));
        (!primary, !applied, p.selection, p.axis)
    });
    let mut tracks = Vec::with_capacity(ports.len());
    for p in ports {
        if stop() { return Err("Motion preview withdrawn".into()); }
        let selection = scene.selections().nth(p.selection).ok_or("Missing motion target")?;
        let target = format!("@{}", control::path(&selection.occurrence));
        let first = plant.sample_axis(p.selection, p.axis, 0, &start)?;
        let mut samples = Vec::with_capacity(comparison.frames.len()+1);
        let mut loads = Vec::with_capacity(comparison.frames.len()+1);
        samples.push([first, first]);
        let rate = *start.get(p.rate).ok_or("Missing initial rate")?;
        loads.push(Load { at_ns:0, level:0., impulse:0., rate, ordinary_rate:rate });
        for f in &comparison.frames {
            samples.push([
                plant.sample_axis(p.selection, p.axis, f.at, &f.state)?,
                plant.sample_axis(p.selection, p.axis, f.at, &f.ordinary)?,
            ]);
            loads.push(Load {
                at_ns:f.at_ns,
                level:*f.action.get(p.effort).ok_or("Missing applied drive port")?,
                impulse:*f.action.get(p.impulse).ok_or("Missing impulse port")?,
                rate:*f.state.get(p.rate).ok_or("Missing final rate")?,
                ordinary_rate:*f.ordinary.get(p.rate).ok_or("Missing ordinary rate")?,
            });
        }
        tracks.push(Track {
            target, selection:p.selection, axis:p.axis, samples, loads,
            label:schema.inputs[p.position].name.clone(),
            rate_unit:schema.inputs[p.rate].unit.clone(),
            effort_unit:schema.outputs[p.effort].unit.clone(),
            impulse_unit:schema.outputs[p.impulse].unit.clone(),
        });
    }
    Clip::new(id.into(), tracks, cancelled)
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
    let mut clip = None;
    let id = Pid::generate().ulid();
    let mut text = String::new();
    let steps = if input.simulate {
        let plant = scene.physical(input.settings.clone())?;
        let mut project = plant.project(input.period_ns, input.periods)?;
        let initial = project.snapshot()?;
        let schema = initial.schema.clone();
        input.require_motion(&schema)?;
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
            if input.authorized_installation.is_some_and(|approved| approved != id) {
                return Err("The approved controller was replaced. Review again".into());
            }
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
        for crossing in stats.membership.iter().take(4) {
            let state = if crossing.entered { "entered" } else { "left" };
            let transient = if crossing.transient { " · transient" } else { "" };
            text.push_str(&format!(
                " · part {} {state} at {} ns · observed {} ns · membership {}{transient}",
                crossing.selection, crossing.at_ns, crossing.observed_ns, crossing.generation,
            ));
        }
        if stats.membership_gaps > 0 {
            text.push_str(&format!(" · {} additional membership events omitted", stats.membership_gaps));
        }
        clip = Some(playback(&id, &scene, &input, &plant, &initial, &comparison, cancelled.clone(), stop)?);
        if !input.settings.program.cues.is_empty() {
            for m in stats.motions.iter().take(4) {
                text.push_str(&format!(
                    " · part {} · {} accepted · {} cancelled · turn {:.5} rad · peak z {:.5} m · impulse {:.4?} N·s",
                    m.selection, m.accepted, m.cancelled, m.accumulated_turn_rad, m.peak_z_m, m.impulse_ns
                ));
                if let Some(t) = m.landed_at_ns {
                    text.push_str(&format!(" · landed at {:.3} ms", t as f64 / 1e6));
                }
                if let Some(e) = m.position_error {
                    text.push_str(&format!(" · tracking error {e:.6} · {} saturated steps", m.saturated_steps));
                }
            }
        }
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
        if let Some(c) = &clip {
            trace["samples"] = json!(&c.samples);
            trace["controller"] = json!(&c.loads);
            trace["axes"] = c.describe();
            trace["playback"] = json!({"target":c.target,"selection":c.selection,"axis":c.axis});
        }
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
                    " · role {} {} {} · {} entries · gain {:.4}",
                    field.selection, active, field.field, field.generation, field.gain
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
    if let Some((schema, path, id)) = &installed
        && store::attached(&control::laboratory(dir)?,schema)?.identity(path)? != *id
    {
        return Err("The installed controller changed during simulation".into());
    }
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
        clip,
        group: None,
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
    renewed: Option<&Value>,
) -> Result<u64, String> {
    let p = host
        .proposal
        .as_ref()
        .filter(|p| p.current(store))
        .ok_or("Preview the current design first")?;
    if p.group.as_ref() != renewed {
        return Err("Keep a group result through its authorized membership query".into());
    }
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
