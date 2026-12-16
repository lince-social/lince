//! A translation drive is an author-side capability on one occurrence.
//! A Rule supplies position and hold time. It cannot choose gains, effort,
//! body, initial state or stops, or silently edit a placement on failure.
use super::{Bench, Pid, Value, control, json, preview};
use lince_journal::model::ModelStore;
use lince_laboratory::geist::control::scene::{
    Scene, motion::{Cue, Drive, Operation, Rail, Settings},
};
use serde::Deserialize;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Position {
    selection: String,
    axis: usize,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub selection: String,
    pub axis: usize,
    pub position_m: f64,
    pub duration_ns: u64,
}

/// Replacing this object creates an entirely new review identity, even if
/// the author entered the same numbers. Removing the motor revokes it.
pub(in crate::driver::bench_castle) struct Motor {
    pub(super) id: String,
    axis: usize,
    identity: String,
    revision: u64,
    settings: Settings,
    period_ns: u64,
}

fn select<B: Bench>(store: &ModelStore, selection: &str) -> Result<Scene, String> {
    if selection.trim().is_empty() || selection.len() > 8192 {
        return Err("Choose one rail occurrence".into());
    }
    let input = preview::Input { selection: selection.into(), ..preview::Input::example() };
    preview::select::<B>(store, &input)
}

impl Motor {
    fn owns(&self, scene: &Scene, rail: &Rail) -> bool {
        rail.writable && rail.axis == self.axis
            && self.identity == scene.channels().identity
            && self.revision == scene.channels().revision
    }

    pub(super) fn attach<B: Bench>(
        host: &mut control::Host, store: &ModelStore, selection: &str, axis: usize,
        mut settings: Settings, drive: Drive, period_ns: u64,
    ) -> Result<String, String> {
        let scene = select::<B>(store, selection)?;
        let rail = scene.rail(axis)?;
        if !rail.writable || drive.axis != axis || drive.stiffness <= 0.
            || !(1..=1_000_000_000).contains(&period_ns)
            || !settings.program.cues.is_empty() || !settings.redesigns.is_empty()
            || settings.mechanism.is_some()
        {
            return Err("Choose a writable rail and a positive position gain with no other controller".into());
        }
        settings.program.drives.clear();
        settings.program.drives.insert(0, drive);
        let physical = scene.physical(settings.clone())?;
        let positions = physical.snapshot()?;
        if positions.schema.inputs.get(axis).is_none_or(|ch| ch.unit != "m")
            || axis >= physical.dimensions() {
            return Err("No such linear actuator on this occurrence".into());
        }
        let id = Pid::generate().ulid();
        let motor = Motor {
            id, axis, identity: scene.channels().identity.clone(),
            revision: scene.channels().revision, settings, period_ns,
        };
        host.reset();
        host.motor = Some(motor);
        Ok(format!(
            "Attached rail drive · {} = {:.6} m · [{}, {}] m · parent {} · axis {:?} · maximum {} N",
            rail.relation, rail.position_m, rail.limits_m[0], rail.limits_m[1],
            rail.parent, rail.axis_world, drive.max_effort
        ))
    }
}

pub(super) fn position<B: Bench>(
    host: &control::Host, store: &ModelStore, args: &Value, guard: Value,
) -> Result<Value, String> {
    let Position { selection, axis } = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
    let resolved = select::<B>(store, &selection)
        .and_then(|scene| scene.rail(axis).map(|rail| (scene, rail)));
    let (scene, rail) = match resolved {
        Ok(observation) => observation,
        Err(reason) => return Ok(json!({"position_m":null,"valid":false,"unit":"m",
            "reason":reason,"guard":guard,"drive":null})),
    };
    let offer = host.motor.as_ref().filter(|m| m.owns(&scene, &rail)).map(|m| {
        let body = m.settings.overrides.get(&0).unwrap_or(&m.settings.body);
        json!({"id":m.id,"member":"bench/target","settings":m.settings.program.drives[&0],
            "stops_m":m.settings.program.stops_m.get(&0),"mass_kg":body.mass_kg,
            "period_ns":m.period_ns,"max_duration_ns":m.settings.program.max_duration_ns})
    });
    Ok(json!({"position_m":rail.position_m,"unit":"m","valid":true,"rail":rail,
        "guard":guard,"drive":offer,"source":"committed"}))
}

pub(super) fn target<B: Bench>(
    host: &control::Host, store: &ModelStore, request: Target,
) -> Result<preview::Input, String> {
    let Target { selection, axis, position_m, duration_ns } = request;
    let scene = select::<B>(store, &selection)?;
    let rail = scene.rail(axis)?;
    let motor = host.motor.as_ref().filter(|m| m.owns(&scene, &rail))
        .ok_or("Attach a position drive to this rail before requesting a target")?;
    if !(rail.limits_m[0]..=rail.limits_m[1]).contains(&position_m)
        || duration_ns == 0 || !duration_ns.is_multiple_of(motor.period_ns)
    {
        return Err("Choose a reachable rail coordinate and a whole number of positive motor periods".into());
    }
    let periods = u32::try_from(duration_ns / motor.period_ns).map_err(|_| "Target interval too long")?;
    let mut settings = motor.settings.clone();
    settings.program.cues.push(Cue {
        id: 1, selection: 0, at_ns: 0,
        operation: Operation::Target { position: Some(position_m), velocity: 0., duration_ns },
    });
    let input = preview::Input {
        selection, settings, period_ns: motor.period_ns, periods, simulate: true,
        ..preview::Input::default()
    };
    input.check_motion()?;
    Ok(input)
}

pub(super) fn receipt(outcome: &mut Value, motor: &Motor) -> Result<(), String> {
    let trace = &outcome["comparison"];
    let report = &trace["motion"]["motions"][0];
    let requested = report["target"].as_f64().ok_or("No accepted rail target")?;
    let samples = trace["samples"].as_array().ok_or("Missing rail trajectory")?;
    let measured = samples.last().and_then(|pair| pair[0]["joint"].as_f64())
        .ok_or("Missing final rail position")?;
    outcome["tracking"] = json!({
        "drive":motor.id,"axis":motor.axis,"requested_m":requested,"position_m":measured,
        "error_m":requested-measured, "applied_effort_n":report["applied_effort"],
        "saturated_steps":report["saturated_steps"], "bounded_steps":trace["motion"]["bounded"],
        "samples":samples.len(),"source":"private simulation"
    });
    Ok(())
}
