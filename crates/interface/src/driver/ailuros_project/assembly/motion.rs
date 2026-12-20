//! Simulation only. Every run reads a solved, immutable assembly. Prescribed
//! wheel angles never travel through the placement or physical service editor.
use super::super::{
    part::materials,
    studies::{
        self, Field, Inputs, Key, Point,
        forms::{self, Study},
        jobs::Job,
    },
};
use super::*;
use lince_dynamics::jointed::{
    assembly::{
        self as mapping, Assembly, FloorContact, MassProperties, MassTable, Provenance, Source,
    },
    study::{
        self, ContactParameters, Frame as Basis, Input, StudyFile, StudySettings, Travel as Pose2,
    },
};
use serde::{Deserialize, Serialize};

mod branch;
mod drives;
mod mass;
pub(crate) mod powered;
mod replay;
mod road;
use lince_dynamics::articulation::spatial::{self, Mechanism};
#[cfg(test)]
mod tests;
mod timeline;
pub(crate) use timeline::{Sample, Timeline};

const SOLVER: &str = concat!("Ailuros motion/1 · ", env!("CARGO_PKG_VERSION"));

pub(crate) fn key(id: &str) -> Result<Key, String> {
    Key::new("motion", id)
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Site {
    slot: String,
    local_mm: [f64; 3],
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Command {
    time_ns: u64,
    turns: [f64; 2],
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    contacts: [Site; 3],
    radius_mm: f64,
    start: [f64; 3],
    floor: lince_dynamics::jointed::ground::Surface,
    sensor: road::Sensor,
    branch: Option<branch::Branch>,
    commands: Vec<Command>,
    settings: StudyFile,
    measured: Vec<mass::Measurement>,
    chassis: String,
    drives: Vec<drives::Drive>,
}

fn slot(input: &handoff::MotionInput, text: &str) -> Result<SlotId, String> {
    let ordinal = text.strip_prefix('#').and_then(|s| s.parse::<usize>().ok());
    input
        .members
        .iter()
        .find(|m| Some(m.number) == ordinal || m.slot.to_string() == text)
        .map(|m| m.slot)
        .ok_or_else(|| format!("No assembly slot {text}. Use #number or a saved slot"))
}

fn ns(text: &str, scale: f64) -> Result<u64, String> {
    let n = forms::number(text)? * scale;
    if !(0.0..=3.6e12).contains(&n) || (n - n.round()).abs() > 1e-3 {
        return Err("Use whole nanoseconds in a run up to one hour".into());
    }
    Ok(n.round() as u64)
}

fn series(s: &str) -> Result<Vec<Command>, String> {
    let mut out = Vec::new();
    for row in s.split(';').filter(|row| !row.trim().is_empty()) {
        let cols = row.split_whitespace().collect::<Vec<_>>();
        let [time, l, r] = cols.as_slice() else {
            return Err("Each prescribed sample takes seconds and left and right turns".into());
        };
        let knot = Command {
            time_ns: ns(time, 1e9)?,
            turns: [forms::number(l)?, forms::number(r)?],
        };
        if knot.turns.iter().any(|v| v.abs() > 1e6)
            || out
                .last()
                .is_some_and(|v: &Command| v.time_ns >= knot.time_ns)
        {
            return Err("Use increasing sample times and finite cumulative wheel turns".into());
        }
        out.push(knot);
    }
    if !(2..=128).contains(&out.len()) || out[0].time_ns != 0 || out[0].turns != [0.; 2] {
        return Err("Start the command at 0 0 0 and give up to 128 samples".into());
    }
    Ok(out)
}

struct Model {
    assembly: Assembly,
    frames: Vec<Basis>,
    // Original attachment points in axle axes, before shifting any slide's
    // solver zero to the held pose of a service branch.
    anchors: Vec<[[f64; 3]; 2]>,
    half: Vec<[f64; 3]>,
    chassis: usize,
    floor: [usize; 3],
    base: study::RollingBase,
    contact_axes: [[[f64; 3]; 3]; 3],
    report: String,
}

fn resolve(
    s: &Session,
    geometry: &handoff::MotionInput,
    c: &Config,
    inputs: &mut Inputs,
) -> Result<Model, String> {
    let mut floor = Vec::new();
    let mut p = [[0.; 3]; 3];
    let mut axes = [[[0.; 3]; 3]; 3];
    for (i, site) in c.contacts.iter().enumerate() {
        let id = slot(geometry, &site.slot)?;
        let pose = geometry
            .poses
            .get(&id)
            .ok_or("No solved pose for this contact")?;
        let at_m = site.local_mm.map(|x| x * 1e-3);
        p[i] = pose.apply(at_m);
        axes[i] = Basis::common("part")
            .basis
            .map(|v| lince_scene::doc::rotate(pose.rotation, v));
        floor.push(FloorContact {
            occurrence: vec![id],
            at_m,
        });
    }
    let [left, right, caster] = p;
    let [dx, dy, dz] = model::sub(left, right);
    let track = dx.hypot(dy);
    if !(1e-4..=100.).contains(&track) || dz.abs() > 1e-9 || (caster[2] - left[2]).abs() > 1e-9 {
        return Err("The wheel contacts must be distinct. Put both wheels and the caster on one floor plane".into());
    }
    let reference = Basis {
        name: "axle".into(),
        origin_m: model::scale(model::add(left, right), 0.5),
        basis: [
            [dy / track, -dx / track, 0.],
            [dx / track, dy / track, 0.],
            [0., 0., 1.],
        ],
    };
    if reference.from_common(caster)[0].abs() < 1e-5 {
        return Err("Move the caster away from the drive axle line".into());
    }
    let contact_axes =
        axes.map(|frame| frame.map(|axis| reference.basis.map(|v| model::dot(v, axis))));
    let (table, notes) = mass::table(s, geometry, c, inputs)?;
    let mut assembly = mapping::from_solved(
        s.scene(),
        geometry.root,
        &geometry.poses,
        &table,
        &floor,
        &reference,
    )
    .map_err(|e| e.to_string())?;
    if assembly.constraints.len() != geometry.kinematics.constraints.len() + 3 {
        return Err("The selected assembly changed during transfer".into());
    }
    let mut floor = [usize::MAX; 3];
    for (index, source) in assembly.sources.iter().enumerate() {
        if let Source::Floor(which) = source {
            floor[*which] = index;
        }
    }
    if floor.contains(&usize::MAX) {
        return Err("Three floor reactions are needed".into());
    }
    let report = format!(
        "{} · {} · track {:.4} mm · caster {:?} mm · {} kg · centre {:.6?} m in axle frame",
        handoff::motion(&geometry.kinematics),
        notes,
        track * 1000.,
        reference.from_common(caster).map(|x| x * 1000.),
        assembly.transformed.total_mass_kg,
        assembly.transformed.centre_m
    );
    let report = format!("{report} · {}", drives::check(&assembly, c)?);
    let anchors = assembly.constraints.iter()
        .map(|j| [j.anchor_a.origin_m, j.anchor_b.origin_m])
        .collect();
    let mut report = report;
    if c.branch.is_some() {
        report += &format!(
            " · {} · {}",
            branch::shift(&mut assembly, c),
            geometry.intervals.join(" | ")
        );
    }
    let chassis_slot = slot(geometry, &c.chassis)?;
    let chassis = assembly
        .bodies
        .iter()
        .position(|b| b.occurrence.get(1) == Some(&chassis_slot))
        .ok_or("Choose a chassis occurrence")?;
    let mut frames = Vec::new();
    let mut half = Vec::new();
    for body in &assembly.bodies {
        if body.is_ground() {
            frames.push(Basis::common("floor"));
            half.push([track, track, c.radius_mm / 1000.]);
            continue;
        }
        let slot = body.occurrence[1];
        let pose = &geometry.poses[&slot];
        let basis = Basis::common("part").basis.map(|v| {
            let axis = lince_scene::doc::rotate(pose.rotation, v);
            reference.basis.map(|u| model::dot(u, axis))
        });
        frames.push(Basis {
            name: slot.to_string(),
            basis,
            origin_m: reference.from_common(pose.metres()),
        });
        let principal = spatial::principal(body.inertia_kg_m2)?;
        let mut reach = [0f64; 3];
        for b in geometry.boxes.iter().filter(|b| b.slot == slot) {
            for pt in b.corners() {
                let r = model::sub(reference.from_common(model::scale(pt, 1e-3)), body.centre_m);
                let v = lince_scene::doc::rotate(spatial::inverse(principal.rotation), r);
                for d in 0..3 {
                    reach[d] = reach[d].max(v[d].abs() + b.limit_mm * 1e-3);
                }
            }
        }
        if reach.contains(&0.) {
            return Err(format!("No solid envelope for {slot}"));
        }
        half.push(reach);
    }
    Ok(Model {
        assembly,
        frames,
        anchors,
        half,
        chassis,
        floor,
        base: study::RollingBase {
            wheel_radius_m: c.radius_mm / 1000.,
            track_m: track,
        },
        contact_axes,
        report,
    })
}
fn snapshot(s: &Session) -> Result<handoff::MotionInput, String> {
    let scene = handoff::transfer(s, s.generation().0, &Travel::new())?;
    if scene.members.len() > 64 || scene.kinematics.constraints.len() > 64 {
        return Err("Select an assembly with at most 64 body slots and 64 mates".into());
    }
    Ok(scene)
}

fn parse(
    s: &Session,
    [
        left,
        right,
        caster,
        radius,
        start,
        grade,
        contact,
        step,
        commands,
        measured,
        chassis,
        drive,
        sensor,
        parent,
    ]: [String; 14],
) -> Result<Config, String> {
    let g = snapshot(s)?;
    let site = |text: &str| -> Result<Site, String> {
        let (id, location) = text
            .split_once(char::is_whitespace)
            .ok_or("Give a wheel or caster slot followed by x,y,z in local mm")?;
        Ok(Site {
            slot: slot(&g, id)?.to_string(),
            local_mm: forms::vector(location)?,
        })
    };
    let contacts = [site(&left)?, site(&right)?, site(&caster)?];
    let [friction, restitution, slip_tolerance] = forms::vector(&contact)?;
    let settings = StudySettings {
        step_ns: ns(&step, 1e6)?,
        contact: ContactParameters {
            friction,
            restitution,
            slip_tolerance,
        },
        ..Default::default()
    }
    .to_file();
    let mut c = Config {
        branch: None,
        drives: drives::parse(&drive)?,
        chassis: slot(&g, &chassis)?.to_string(),
        contacts,
        radius_mm: forms::positive(&radius)?,
        start: forms::vector(&start)?,
        floor: road::floor(&grade)?,
        sensor: road::Sensor::parse(&g, &sensor)?,
        commands: series(&commands)?,
        settings,
        measured: mass::parse(&g, &measured)?,
    };
    let mut inputs = Inputs::default();
    c.branch = branch::read(s, &c, &parent, &mut inputs)?;
    validate(&c)?;
    let g = if c.branch.is_some() {
        branch::geometry(s, &c, &mut inputs)?
    } else {
        g
    };
    let model = resolve(s, &g, &c, &mut inputs)?;
    c.settings.initial.bodies = spatial::initial(&model.assembly)?;
    Ok(c)
}

fn validate(c: &Config) -> Result<(), String> {
    let settings =
        StudySettings::from_json(&serde_json::to_string(&c.settings).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let step = settings.step_ns;
    c.floor.check(c.radius_mm * 1e-3)?;
    if settings.initial.at_ns != 0 || step % 2 != 0 {
        return Err(
            "Start at zero and use an even number of nanoseconds so the step can be halved".into(),
        );
    }
    let p = settings.contact;
    if !(1e-3..=1e4).contains(&c.radius_mm)
        || !(0.0..=5.).contains(&p.friction)
        || !(0.0..=1.).contains(&p.restitution)
        || !(1e-8..=1.).contains(&p.slip_tolerance)
        || !(1000..=100_000_000).contains(&step)
    {
        return Err("Review radius, friction (0–5), restitution (0–1), slip tolerance and step (0.001–100 ms)".into());
    }
    if c.start.iter().any(|v| v.abs() > 1e6)
        || c.contacts
            .iter()
            .any(|p| p.local_mm.iter().any(|v| v.abs() > 100_000.))
    {
        return Err("Review initial pose or local contact coordinate".into());
    }
    if c.commands.len() < 2
        || c.commands.len() > 128
        || c.commands[0].time_ns != 0
        || c.commands[0].turns != [0.; 2]
        || c.commands.windows(2).any(|w| w[0].time_ns >= w[1].time_ns)
        || c.commands.iter().any(|k| {
            k.time_ns % step != 0
                || k.time_ns / step > 10_000
                || k.turns.iter().any(|v| v.abs() > 1e6)
        })
    {
        return Err(
            "Commands must start at zero and fall on increasing ticks within 10000 steps".into(),
        );
    }
    Ok(())
}

fn freeze(s: &Session, k: Key, c: Config) -> Result<Job, String> {
    prepare_run(s, k, c, None)
}
fn prepare_run(
    s: &Session,
    k: Key,
    c: Config,
    restore: Option<replay::Resume>,
) -> Result<Job, String> {
    validate(&c)?;
    let mut inputs = k.inputs(s, [])?;
    let g = branch::geometry(s, &c, &mut inputs)?;
    if inputs.0.contains_key(&k.output()) {
        return Err("Save the branch under a new name outside the parent history".into());
    }
    for path in s.sources().keys().filter(|path| {
        path.starts_with("assembly/")
            || path.starts_with("mechanical/")
            || path.starts_with("bench/")
            || path.ends_with(".kicad_pcb")
    }) {
        inputs.add(s, path)?;
    }
    let model = resolve(s, &g, &c, &mut inputs)?;
    let keys = replay::keys(&model, &c, &inputs, &k)?;
    if let Some(ref resume) = restore {
        resume.check(&keys)?;
    }
    Ok(Box::new(move || {
        let (trace, points) = timeline::run(&c, &model, keys, restore)?;
        use lince_ailuros_project::study::portable::{Calculation, Details};
        use serde_json::json;
        let step = c.settings.step_ns;
        let end = c.commands.last().ok_or("Missing motion commands")?.time_ns;
        let finished=trace.samples.last().is_some_and(|p|p.at_ns==end)
            && !trace.ground_report.contains("half step refused")
            && trace.samples.iter().all(|sample|sample.contact.is_some());
        let record=Calculation::new("Rigid assembly and prescribed wheel angles",finished,Details{
            settings:json!({"chassis":c.chassis,"radius_mm":c.radius_mm,"units":c.settings.units,
                "wheel_model":"ideal rolling","load_model":"quasistatic normal reactions"}),
            mesh:json!({"discretization":"rigid bodies","masses":trace.contributions.len(),
                "inertia_kg_m2":trace.inertia_kg_m2}),
            boundaries:json!({"floor":c.floor,"start":c.start,"initial_state":"study settings"}),
            loads:json!({"commands":c.commands.len(),"units":"turns","forces":"at the contact sites",
                "drives":c.drives.len(),"measurements":c.measured.len()}),
            contact:json!({"parameters":c.settings.contact,"sites":c.contacts}),
            time:json!({"start_ns":0,"step_ns":step,"end_ns":end,"samples":trace.samples.len()}),
            errors:json!({"half_step_ns":step/2,"comparison":trace.ground_report}),
        });
        k.computed(inputs, SOLVER, trace, points,record)
    }))
}

/// Only current, solved samples are available to coupled studies. Historical
/// branches can still be compared in the motion inspector.
pub(crate) fn trace(s: &Session, id: &str, read: &mut Inputs) -> Result<Timeline, String> {
    let k = key(id)?;
    let f = k.result::<Timeline>(s)?;
    if f.producer != SOLVER || f.data.keys.solver != replay::solver() {
        return Err("Run the motion study with the current solver".into());
    }
    read.include(&f.inputs)?;
    read.add(s, &k.output())?;
    Ok(f.data)
}
impl Timeline {
    pub(crate) fn sample(&self, at_ns: u64) -> Result<&Sample, String> {
        self.samples
            .binary_search_by_key(&at_ns, |p| p.at_ns)
            .ok()
            .map(|i| &self.samples[i])
            .ok_or_else(|| format!("No motion sample at {at_ns} ns"))
    }
}
struct Motion;
fn index(trace: &Timeline, text: &str) -> Result<usize, String> {
    let k = match text {
        "" | "last" => trace
            .samples
            .len()
            .checked_sub(1)
            .ok_or("No motion samples")?,
        "rest" => trace
            .samples
            .iter()
            .rposition(|p| p.at_rest && p.at_ns != 0)
            .ok_or("No rest after starting. Hold both angles constant for a step")?,
        _ => text.parse().map_err(|_| "Choose a step, last or rest")?,
    };
    if k >= trace.samples.len() {
        return Err(format!(
            "Choose step 0 to {}",
            trace.samples.len().saturating_sub(1)
        ));
    }
    Ok(k)
}

impl Study<14> for Motion {
    type Config = Config;
    type Output = Timeline;
    const TITLE: &'static str = "Motion study";
    const KIND: &'static str = "motion";
    const BUDGET_MS: u64 = 10000;
    fn parse(&self, shared: &Shared, v: [String; 14]) -> Result<Config, String> {
        parse(&shared.session.borrow(), v)
    }
    fn fields(&self, c: &Config) -> [String; 14] {
        let [l, r, tail] = c
            .contacts
            .each_ref()
            .map(|p| format!("{} {}", p.slot, forms::list(p.local_mm)));
        let par = c.settings.contact;
        [
            l,
            r,
            tail,
            c.radius_mm.to_string(),
            forms::list(c.start),
            road::text(&c.floor),
            forms::list([par.friction, par.restitution, par.slip_tolerance]),
            (c.settings.step_ns as f64 / 1e6).to_string(),
            c.commands
                .iter()
                .map(|v| format!("{} {} {}", v.time_ns as f64 / 1e9, v.turns[0], v.turns[1]))
                .collect::<Vec<_>>()
                .join("; "),
            c.measured
                .iter()
                .map(mass::Measurement::text)
                .collect::<Vec<_>>()
                .join("; "),
            c.chassis.clone(),
            c.drives
                .iter()
                .map(drives::text)
                .collect::<Vec<_>>()
                .join("; "),
            c.sensor.text(),
            c.branch
                .as_ref()
                .map(branch::Branch::text)
                .unwrap_or_default(),
        ]
    }
    fn destination(&self, s: &Session, k: &Key, c: &Config) -> Result<(), String> {
        if let Some(parent) = &c.branch {
            let base = key(&parent.parent)?;
            let prior = base.result::<Timeline>(s)?;
            if k == &base || prior.inputs.0.contains_key(&k.output()) {
                return Err(
                    "Give the new run its own name to retain the parent and its ancestors".into(),
                );
            }
        }
        Ok(())
    }
    fn prepare(&self, s: &Session, k: Key, c: Config) -> Result<Job, String> {
        freeze(s, k, c)
    }
    fn inspect(
        &self,
        s: &Session,
        _: &Config,
        f: &Field<Timeline>,
        text: &str,
    ) -> Result<String, String> {
        if f.producer != SOLVER || f.data.keys.solver != replay::solver() {
            return Err("The motion solver changed. Run the study again.".into());
        }
        let mut words = text.split_whitespace();
        let query = words.next().unwrap_or("last");
        if query == "grip" {
            let i = index(&f.data, words.next().unwrap_or("last"))?;
            let mut report = road::inspect(&f.data, i)?;
            for other in words.take(3) {
                let t = trace(s, other, &mut Inputs::default())?;
                let time = f.data.samples[i].at_ns;
                let j = t
                    .samples
                    .binary_search_by_key(&time, |p| p.at_ns)
                    .map_err(|_| format!("No {other} ground sample at {time} ns"))?;
                report += &format!(" | {other} · {}", road::inspect(&t, j)?);
            }
            return Ok(report);
        }
        if query == "mass" {
            return if let Some(n) = words.next() {
                let i = n
                    .trim_start_matches('#')
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .ok_or("Give a body number after mass")?;
                f.data
                    .contributions
                    .get(i)
                    .cloned()
                    .ok_or_else(|| "No such mass contribution".into())
            } else {
                Ok(format!(
                    "About the assembly centre in axle axes · inertia {:.9?} kg m² · {} | {}",
                    f.data.inertia_kg_m2,
                    f.data.report,
                    f.data.contributions.join(" | ")
                ))
            };
        }
        let i = index(&f.data, query)?;
        let sample = &f.data.samples[i];
        let mut report = format!(
            "step {i}/{} · {} · {}",
            f.data.samples.len() - 1,
            sample.summary(),
            f.data.report
        );
        if let Some(other) = words.next() {
            let candidate = trace(s, other, &mut Inputs::default())?;
            if !sample.at_rest {
                return Err("Pause at a rest sample before comparing a pod or head".into());
            }
            let b = candidate
                .samples
                .iter()
                .find(|p| p.at_ns == sample.at_ns && p.at_rest)
                .ok_or("Choose a time at rest on both timelines")?;
            let delta = [0, 1, 2].map(|i| b.normal_n[i] - sample.normal_n[i]);
            report.push_str(&format!(
                " | {other} · {} · load change {delta:.5?} N",
                b.summary()
            ));
        }
        Ok(report)
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, state: Rc<RefCell<State>>) {
    let form = forms::panel(
        w,
        body,
        view,
        Motion,
        &[
            "Start from Assembly at zero joint travel. Only simulation is affected. Enter #occurrence or slot and each contact point in local mm, for example #2 0,0,-50.",
            "The axle points right to left. Forward is axle × up. Initial pose takes x,y mm and heading degrees. Floor takes grade degrees and rolling resistance. Contact takes friction, restitution, slip tolerance m/s.",
            "Append threshold start, height and width in mm to Floor profile for a raised cosine across the path. For example 0,0.01,250,4,60. Choose a sensor slot and its local forward vector.",
            "Inspect grip 20 for the friction prediction at step 20. Append saved names to compare surfaces at that time, for example grip last level slope threshold. Use grip-left, grip-right or grip-caster for loads.",
            "Separate commands with semicolons. Each takes seconds, cumulative left turns and right turns. For example 0 0 0; 1 1 1; 2 1 1 holds at rest in the second interval.",
            "Optional measured rows take slot, kg,error, centre x,y,z mm, centre tensor xx,yy,zz,xy,yz,xz kg m² and evidence. Separate rows with semicolons.",
            "Joint drives take mate number, drag target, motor values and switch-off seconds. For example 1 0.3 0.2,12,4,0.002,0.01,3,0.9 1. Separate drives with semicolons. Unlisted mates are passive.",
            "Motor values are stall effort, free speed, reduction, output backlash, output damping, stiffness and efficiency. Use Nm, radians, seconds for a hinge or N, metres, seconds for a slide. Set effort to zero for passive motion.",
            "Use #2/#1 for the first child of the second occurrence. A measured parent replaces its children. Inspect mass or mass #2 for mass shares, provenance and inertia.",
            "Loads and heat can use motion, the run name, a site and nanoseconds. Choose left, right, caster or a mate end such as mate1-a or mate1-b after the first step. Joint results use metres, radians and seconds.",
            "Branch at rest under a new name. Give parent, step, side, off and replacement, for example first rest left off measured or first 200 left off mechanical/pod.json. Update Measured bodies for the new pod. This simulates a power-off swap with the same mounting frames.",
            "Branch time starts at zero at the parent stop. Pose and odometry carry over. Set a new sequence of turns from zero, save and run. The physical installation stays unchanged.",
            "Inspect a step, last or rest. At rest append the name of another saved run to compare wheel loads at that time.",
        ],
        [
            ("Left wheel", "", 180.),
            ("Right wheel", "", 180.),
            ("Caster", "", 180.),
            ("Wheel radius mm", "", 95.),
            ("Initial base pose", "0,0,0", 110.),
            ("Floor profile", "0,0", 110.),
            ("Wheel contact", "0.8,0,0.001", 140.),
            ("Motion step ms", "10", 90.),
            ("Prescribed turns", "", 285.),
            ("Measured bodies", "", 320.),
            ("Motion chassis", "#1", 160.),
            ("Joint drives", "", 310.),
            ("Sight direction", "#1 1,0,0", 162.),
            ("Power-off branch", "", 260.),
        ],
        "last",
    );
    drives::controls(w, view, &form, state);
    replay::controls(w, view, &form);
    let row = look::wrap_row(w, form.section);
    for (text, action) in [
        ("Previous instant", -1),
        ("Next instant", 1),
        ("Pause at rest", 0),
    ] {
        let v = view.clone();
        look::button(w, row, text, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let result = (|| -> Result<usize, String> {
                let f = key(look::field_text(w, form.id).trim())?
                    .result::<Timeline>(&shared.session.borrow())?;
                let tokens = look::field_text(w, form.query);
                let i = index(&f.data, tokens.split_whitespace().next().unwrap_or("last"))?;
                if action == 0 {
                    return f
                        .data
                        .samples
                        .iter()
                        .enumerate()
                        .skip(i)
                        .find(|(_, p)| p.at_rest)
                        .map(|(i, _)| i)
                        .ok_or_else(|| "No following rest. Hold both angles constant.".into());
                }
                Ok(i.saturating_add_signed(action)
                    .min(f.data.samples.len() - 1))
            })();
            match result {
                Ok(i) => w.set_field_text(form.query, &i.to_string()),
                Err(e) => v.say(w, e),
            }
        });
    }
}

pub(in crate::driver::ailuros_project) fn repeat(
    s: &Session, key: &Key,
) -> Result<(&'static str, Job), String> {
    let job = freeze(s,key.clone(),key.read(s)?)?;
    Ok((SOLVER, job))
}
