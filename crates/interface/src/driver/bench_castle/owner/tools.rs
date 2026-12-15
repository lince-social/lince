//! Native fields and buttons call exactly the same preview and adoption
//! operations as the supervisor. Socket paths originate only in local input.
use super::{Arc, AtomicBool, Bench, Path, control, preview};
use lince_journal::model::ModelStore;
use lince_laboratory::geist::control::{
    scene::motion::{Area, Cue, Interpolation, Operation, Release, Settings, Space},
    store,
};

pub(in crate::driver::bench_castle) const FIELDS: &[(&str, &str)] = &[
    ("Motion period in ms", "20"),
    (
        "Mass kg, inertia kg·m², damping per s, gravity z m/s²",
        "1,1,0,0",
    ),
    ("Area centre x,y,z and half extents x,y,z in m", ""),
    ("Physical drives (index=value)", "0=0.25"),
    ("Private design edits (index=value)", ""),
    ("Motion settings JSON (optional full override)", ""),
    ("Engineering checks JSON (optional)", "[]"),
    ("Coupled boxes and hinges JSON (optional)", ""),
    ("Move by x, y, z in m, turn about world z in degrees, time in ms", "0.1,0,0,30,1000"),
    ("Impulse in N·s, then offset from centre in m (world x,y,z)", "0,0,1,0,0,0"),
    ("Motion program JSON (optional, replaces settings.program)", ""),
    ("Motion target index, starting at 0", "0"),
    ("Cycle count, interval in ms", "1,12000"),
    ("Rail axis index, starting at 0", "0"),
    ("Rail stiffness N/m, damping N·s/m, force limit N", "100,20,10"),
    ("Rail target in m, duration in ms", "0.2,2000"),
];

const INSPECT: &str = "Inspect motion channels";
const OFFER: &str = "Send motion to Geist";
const EDIT: &str = "Preview redesign";
const DRIVE: &str = "Preview physical drive";
const POLICY: &str = "Preview motion controller";
const MOVE: &str = "Move object";
const PUSH: &str = "Add momentum";
const CYCLE: &str = "Run motion program";
const ATTACH: &str = "Attach rail drive";
const DETACH: &str = "Remove rail drive";
const TARGET: &str = "Preview rail target";
const KEEP: &str = "Keep private candidate";

pub(in crate::driver::bench_castle) const ACTIONS: &[&[&str]] =
    &[&[INSPECT, OFFER], &[EDIT, DRIVE], &[MOVE, PUSH, CYCLE], &[ATTACH, TARGET, DETACH], &[POLICY, KEEP]];

fn numbers<const N: usize>(text: &str) -> Result<[f64; N], String> {
    let values = text
        .split(',')
        .map(|s| {
            s.trim()
                .parse::<f64>()
                .map_err(|_| "Choose comma-separated numbers")
        })
        .collect::<Result<Vec<_>, _>>()?;
    values
        .try_into()
        .map_err(|_| format!("Enter {N} comma-separated values"))
}

fn settings(fields: &[String]) -> Result<Settings, String> {
    let extra = fields.get(11).map_or("", |s| s.trim());
    if !extra.is_empty() {
        return serde_json::from_str(extra).map_err(|e| e.to_string());
    }
    let mut s = Settings::default();
    let [mass, inertia, damping, g] = numbers(fields.get(7).ok_or("Enter mass and inertia")?)?;
    s.body.mass_kg = mass;
    s.body.inertia_kg_m2 = inertia;
    s.body.damping_per_s = damping;
    s.gravity_m_s2[2] = g;
    let area = fields.get(8).map_or("", |s| s.trim());
    if !area.is_empty() {
        let [x, y, z, a, b, c] = numbers(area)?;
        s.area = Some(Area {
            centre_m: [x, y, z],
            half_m: [a, b, c],
            margin_m: (0.02_f64).min(0.1 * a.min(b).min(c)),
            ..Area::default()
        });
    }
    Ok(s)
}

pub(in crate::driver::bench_castle) fn native<B: Bench>(
    host: &mut control::Host,
    store: &mut ModelStore,
    dir: &Path,
    action: &str,
    fields: &[String],
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    if action == DETACH {
        host.motor = None;
        host.reset();
        return Ok("Removed rail drive and discarded its private preview".into());
    }
    let selection = fields.first().ok_or("Select a scene part")?.clone();
    if matches!(action, ATTACH | TARGET) {
        let axis = fields.get(19).and_then(|v| v.trim().parse().ok())
            .ok_or("Choose a zero-based rail axis index")?;
        if action == ATTACH {
            let [stiffness, damping, max_effort] = numbers(fields.get(20).ok_or("Set drive gains")?)?;
            let drive = lince_laboratory::geist::control::scene::motion::Drive {
                axis, stiffness, damping, max_effort,
            };
            let period_ns = fields.get(6).and_then(|s| s.trim().parse::<u64>().ok())
                .and_then(|ms| ms.checked_mul(1_000_000)).ok_or("Choose a whole period in ms")?;
            return super::Motor::attach::<B>(host, store, &selection, axis, settings(fields)?, drive, period_ns);
        }
        let (value, ms) = fields.get(21).and_then(|v| v.split_once(',')).ok_or("Enter target and duration")?;
        let position_m = value.trim().parse().map_err(|_| "Invalid target in metres")?;
        let duration_ns = ms.trim().parse::<u64>().ok().and_then(|v| v.checked_mul(1_000_000))
            .ok_or("Choose a whole duration in ms")?;
        let req = super::rail::target::<B>(host, store, super::rail::Target { selection, axis, position_m, duration_ns })?;
        return preview::prepare::<B>(host, store, dir, req, "", Arc::new(AtomicBool::new(false)), stop)
            .map(|(text, _)| text);
    }
    if action == KEEP {
        let entries = control::catalog(store.document())?;
        let targets = control::resolve(&entries, fields)?;
        if host
            .proposal
            .as_ref()
            .is_none_or(|p| !p.scene.matches(&targets))
        {
            return Err("Preview the chosen selection before keeping it".into());
        }
        let receipt = preview::keep(host, store, dir, stop, None)?;
        return Ok(format!("Kept private candidate · receipt {receipt}"));
    }
    let mut req = preview::Input {
        selection,
        ..preview::Input::example()
    };
    if let Some(edits) = fields.get(10).filter(|s| !s.trim().is_empty()) {
        req.edits = control::pairs(edits)?;
    }
    if let Some(text) = fields.get(12).filter(|s| !s.trim().is_empty()) {
        req.requirements = serde_json::from_str(text).map_err(|e| e.to_string())?;
    }
    if action != EDIT {
        req.simulate = true;
        req.periods = fields
            .get(3)
            .and_then(|s| s.trim().parse().ok())
            .ok_or("Choose a number of periods")?;
        req.period_ns = fields
            .get(6)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .and_then(|ms| ms.checked_mul(1_000_000))
            .ok_or("Use a whole period in ms")?;
        req.settings = settings(fields)?;
        if let Some(program) = fields.get(16).filter(|s| !s.trim().is_empty()) {
            req.settings.program = serde_json::from_str(program).map_err(|e| e.to_string())?;
        }
        if matches!(action, MOVE | PUSH | CYCLE) {
            if action != CYCLE {
                let selection = fields.get(17).and_then(|v| v.trim().parse().ok())
                    .ok_or("Choose a zero-based selection index")?;
                let operation = if action == MOVE {
                    let [x, y, z, deg, ms] = numbers(fields.get(14).ok_or("Enter translation, angle and time")?)?;
                    if !ms.is_finite() || !(0.000001..=86_400_000.).contains(&ms) {
                        return Err("Choose a positive move duration within one day".into());
                    }
                    Operation::MoveObject {
                        coordinates_m: [x,y,z], axis: [0.,0.,1.], angle_rad: deg.to_radians(),
                        duration_ns: (ms * 1e6).round() as u64, space: Space::World, relative: true,
                        release: Release::Rest, interpolation: Interpolation::Linear,
                    }
                } else {
                    let [x,y,z,i,j,k] = numbers(fields.get(15).ok_or("Enter an impulse and offset")?)?;
                    Operation::AddMomentum { impulse_ns: [x,y,z], offset_m: [i,j,k], space: Space::World }
                };
                req.settings.program.cues = vec![Cue { at_ns: 0, id: 1, selection, operation }];
            }
            let (count, interval) = fields.get(18).and_then(|s| s.split_once(','))
                .ok_or("Choose a cycle count and a whole interval in ms")?;
            let count = count.trim().parse::<u32>().map_err(|_| "Invalid cycle count")?;
            if count != 1 {
                let cadence = interval.trim().parse::<u64>().ok().and_then(|v| v.checked_mul(1_000_000))
                    .ok_or("Invalid cycle interval")?;
                req.settings.program.repeat(count, cadence)?;
            }
            let end_ns = req.settings.program.end_ns()?.max(if action == PUSH { 500_000_000 } else { 0 });
            if req.period_ns == 0 {
                return Err("Choose a positive decision period".into());
            }
            let minimum = u32::try_from(end_ns.div_ceil(req.period_ns)).map_err(|_| "Preview too long")?;
            req.periods = req.periods.max(minimum);
            req.check_motion()?;
        }
        if let Some(mechanism) = fields.get(13).filter(|s| !s.trim().is_empty()) {
            if req.settings.mechanism.is_some() {
                return Err("Enter the mechanism only once".into());
            }
            req.settings.mechanism =
                Some(serde_json::from_str(mechanism).map_err(|e| e.to_string())?);
        }
    }
    if matches!(action, INSPECT | OFFER) {
        use lince_laboratory::geist::control::Feature;
        let mut scene = preview::select::<B>(store, &req)?;
        if !req.edits.is_empty() {
            scene.apply(&req.edits)?;
        }
        let plant = scene.physical(req.settings)?;
        let snapshot = plant.snapshot()?;
        if action == OFFER {
            if stop() {
                return Err("Motion offer cancelled".into());
            }
            store::offer_motion(
                &control::laboratory(dir)?,
                &plant,
                req.period_ns,
                req.periods,
            )?;
            return Ok(format!(
                "Sent {} motion axes to Geist · choose Use selection to compare or train",
                plant.dimensions()
            ));
        }
        let schema = &snapshot.schema;
        return control::page(
            schema
                .outputs
                .iter()
                .enumerate()
                .map(|(i, c)| format!("#{i} {} [{} … {}] {}", c.name, c.min, c.max, c.unit))
                .chain(
                    schema
                        .inputs
                        .iter()
                        .zip(snapshot.values)
                        .enumerate()
                        .map(|(i, (c, x))| {
                            format!(
                                "sense #{i} {} = {} {}",
                                c.name,
                                x.unwrap_or_default(),
                                c.unit
                            )
                        }),
                ),
            fields,
        );
    }
    if action == DRIVE
        && let Some(text) = fields.get(9).filter(|s| !s.trim().is_empty())
    {
        req.drive = control::pairs(text)?;
    }
    req.installed = action == POLICY;
    let socket = fields.get(5).map_or("", |s| s.trim());
    preview::prepare::<B>(
        host,
        store,
        dir,
        req,
        socket,
        Arc::new(AtomicBool::new(false)),
        stop,
    )
    .map(|(text, _)| text)
}
