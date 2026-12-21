//! Configuration-bound operator trials. No device acquisition or motion API.
mod capability;
mod components;
use super::{
    Castle, caption, delivery,
    studies::{forms, records::*},
    system,
};
use lince_ailuros_project::{
    acceptance::{Limit, campaign::*},
    scene,
    session::Session,
};
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Instant};

pub(super) fn build(s: &Session, configuration: String) -> Result<Build, String> {
    let mut units = BTreeMap::new();
    let doc = s.scene();
    for (slot, p) in &doc.placements {
        let Some(now) = p.installed() else { continue };
        let (_, exchange) = s
            .installation_key(*slot)
            .ok_or("Missing installation record.")?;
        if s.service_phase(*slot)
            .map_err(|e| e.to_string())?
            .is_some_and(|p| !p.in_service())
        {
            return Err(format!(
                "Complete the exchange at {slot} before planning a trial."
            ));
        }
        let design = doc
            .definitions
            .get(&p.definition)
            .ok_or("Missing installed design.")?;
        units.insert(
            slot.to_string(),
            Unit {
                serial: now.unit.to_string(),
                design: format!("{} · {}", design.name, p.definition),
                installed: now.from,
                exchange,
                calibration: now.calibration.map(|p| {
                    lince_ailuros::sensing::revision(
                        &now.unit,
                        now.from,
                        Some((p.metres(), p.rotation)),
                    )
                }),
            },
        );
    }
    if units.is_empty() {
        return Err("Use Physical units to fit serialized units to a built configuration.".into());
    }
    let mut firmware = Pins::new();
    let (_, inventory) = system::inventory_in(s)?;
    for m in inventory.modules {
        for (path, i) in m.installations {
            firmware.insert(
                path,
                format!(
                    "{} · {} · {} · {}",
                    m.placement,
                    i.chip,
                    i.artifact_fingerprint,
                    i.revision.as_deref().unwrap_or("revision unspecified")
                ),
            );
        }
    }
    let inputs = s
        .sources()
        .iter()
        .filter(|(path, _)| {
            !path.ends_with(".capabilities.json")
                && [
                    "assembly/",
                    "bench/",
                    "firmware/",
                    "electronics/",
                    "mechanical/",
                    "materials/",
                    "release/",
                ]
                .iter()
                .any(|k| path.starts_with(k))
        })
        .map(|(path, file)| (path.clone(), file.digest.clone()))
        .collect::<Pins>();
    if !inputs.contains_key(scene::PATH) {
        return Err("Save the installed assembly first.".into());
    }
    Ok(Build {
        project: s.project().0.clone(),
        configuration,
        revision: delivery::revision(s).0,
        inputs,
        units,
        firmware,
    })
}
fn level(d: &str, amount: &str) -> Result<Limit, String> {
    match d {
        "max" => Ok(Limit::AtMost(forms::number(amount)?)),
        "min" => Ok(Limit::AtLeast(forms::number(amount)?)),
        "range" => {
            let [a, b] = forms::vector(amount)?;
            Ok(Limit::Between(a, b))
        }
        _ => Err("Choose max, min or range.".into()),
    }
}
fn basis(word: &str) -> Result<Basis, String> {
    match word {
        "hard" => Ok(Basis::Hard),
        "statistical" => Ok(Basis::Statistical),
        "residual" => Ok(Basis::Residual),
        _ => Err("Use hard or statistical for a measurement. A model may state residual.".into()),
    }
}
fn agree(
    s: &mut Session,
    [
        id,
        mode,
        configuration,
        course,
        workload,
        surface,
        calibration_surface,
        held_out,
        sensor,
        calibration,
        procedure,
        quantity,
        unit,
        limit,
        amount,
        measure,
        method,
        bounds,
        interval,
        uncertainty,
        source,
        previous,
        prior,
        pods,
        drawing,
        solver,
        limits,
        simulations,
        measured,
        stop,
        stationary,
    ]: [String; 31],
) -> Result<String, String> {
    let mode = Mode::read(&mode)?;
    let safety = if mode == Mode::Desk {
        None
    } else {
        Some(super::power::drive::powered::controller::acceptance(
            s,
            &limits,
            &simulations,
            &measured,
            stop,
            stationary,
        )?)
    };
    let build = build(s, configuration)?;
    let repeat = if prior.is_empty() {
        None
    } else {
        Some(sequence::pin(s, &build, &prior, &pods, drawing)?)
    };
    let rule = Rule {
        quantity,
        unit,
        limit: level(&limit, &amount)?,
        method,
        measure: match measure.as_str() {
            "peak" => Measure::Peak,
            "minimum" => Measure::Minimum,
            "last" => Measure::Last,
            _ => return Err("Choose peak, minimum or last before the trial.".into()),
        },
        basis: basis(&bounds)?,
    };
    let prediction = if interval.is_empty() && source.is_empty() && solver.is_empty() {
        None
    } else {
        Some(Prediction {
            solver: (!solver.is_empty()).then_some(solver),
            interval: forms::vector(&interval)?,
            basis: basis(&uncertainty)?,
            source,
        })
    };
    let predecessor = if previous.is_empty() {
        None
    } else {
        Some(plan(s, &previous)?.1)
    };
    freeze(
        s,
        &Plan {
            id,
            mode,
            safety,
            build,
            course,
            workload,
            surface,
            calibration_surface,
            held_out,
            sensor,
            calibration,
            procedure,
            rule,
            prediction,
            predecessor,
            repeat,
        },
    )
}

fn overview(s: &Session, mode: Mode) -> Result<String, String> {
    let mut trials = Vec::new();
    for id in ids(s, PLANS) {
        let (p, _) = plan(s, id)?;
        if p.mode != mode {
            continue;
        }
        let mut statuses = vec![];
        for run in ids(s, RUNS) {
            let (r, agreed) = observation(s, run)?;
            if agreed.id == id {
                statuses.push(format!("{run} · {}", decide(&p, Some(&r)).summary(&p)))
            }
        }
        if statuses.is_empty() {
            statuses.push("unrun".into())
        }
        trials.push(format!(
            "{} · {} · {} · {}",
            p.build.configuration,
            p.id,
            p.rule.quantity,
            statuses.join(" / ")
        ))
    }
    if trials.is_empty() {
        return Ok(format!("{} · unrun", mode.label()));
    }
    Ok(trials.join("\n"))
}
fn inspect(s: &Session, id: &str, run: &str) -> Result<String, String> {
    if run.is_empty() {
        let (p, _) = plan(s, id)?;
        return Ok(format!(
            "{}\n{} · {}",
            p.details(),
            Plan::path(id),
            p.build
                .current(s)
                .err()
                .unwrap_or_else(|| "Inputs current".into())
        ));
    }
    let (r, p) = observation(s, run)?;
    if !id.is_empty() && id != p.id {
        return Err(format!(
            "Run {run} belongs to {}. Use Compare earlier trial for a different limit.",
            p.id
        ));
    }
    let decision = decide(&p, Some(&r));
    let mut text = vec![
        p.details(),
        format!(
            "{} · {} · {} · {} · {} ns · {}",
            Run::path(run),
            r.operator,
            r.recorded,
            r.instrument,
            r.duration_ns,
            r.actual
        ),
        p.build.current(s).map_or_else(
            |e| format!("Historical · {e}"),
            |_| "Current measured inputs".into(),
        ),
        decision.summary(&p),
        correction::deviations(&p, &decision),
    ];
    for i in decision
        .indices
        .into_iter()
        .flatten()
        .collect::<std::collections::BTreeSet<_>>()
    {
        let point = &r.trace[i];
        text.push(format!(
            "Sample {} · {} ns · {} ± {} {}",
            i + 1,
            point.ns,
            point.value,
            point.error,
            p.rule.unit
        ));
    }
    Ok(text.join("\n"))
}

fn editor(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    caption(
        w,
        body,
        "Freeze the course, workload, procedure and bound on the installed assembly. Use a separate plan name for each quantity or revision. Start and stop delimit a measured interval only.",
    );
    let settings = fields(
        w,
        body,
        [
            ("Acceptance plan", "", 140.),
            ("Method of use", "desk", 120.),
            ("Built configuration", "", 150.),
            ("Course", "", 200.),
            ("Workload and drawing revision", "", 240.),
            ("Load or surface", "", 180.),
            ("Calibration load or surface", "", 180.),
            ("Held-out load or surface", "", 180.),
            ("Installed sensor serial", "", 155.),
            ("Calibration record", "", 210.),
            ("Procedure and revision", "", 250.),
            ("Measured quantity", "", 170.),
            ("Unit", "", 85.),
            ("Limit type", "max", 90.),
            ("Limit or low,high", "", 130.),
            ("Trace statistic", "peak", 95.),
            ("Measurement and uncertainty method", "", 240.),
            ("Measurement bounds", "hard", 112.),
            ("Prediction low,high", "", 145.),
            ("Prediction bounds", "hard", 120.),
            ("Model revision or calculation", "", 220.),
            ("Earlier plan to compare", "", 150.),
            ("Preceding workload run", "", 170.),
            ("Left, right pod serials", "", 170.),
            ("Saved drawing member", "", 245.),
            ("Required solver job, if any", "", 180.),
            ("Operating limits study", "", 180.),
            ("Stop scenarios · link, unknown, calibration", "", 240.),
            ("Measured stop trial names, if exercised", "", 235.),
            ("Supervisor and local stop", "", 200.),
            ("Stationary fallback and ordinary input", "", 250.),
        ],
    );
    caption(
        w,
        body,
        "For moving trials, give three comma-separated Stop scenario names for the adopted controller. Use separate measured trial names for real equipment. Safety evidence never enables motion.",
    );
    let row = look::wrap_row(w, body);
    action(w, row, v, "Review stop evidence", move |w, s| {
        let [limits, simulations, measured, stop, stationary] = values(
            w,
            [
                settings[26],
                settings[27],
                settings[28],
                settings[29],
                settings[30],
            ],
        );
        super::power::drive::powered::controller::acceptance(
            s,
            &limits,
            &simulations,
            &measured,
            stop,
            stationary,
        )
        .map(|review| review.summary())
    });
    action(w, row, v, "Freeze acceptance criteria", move |w, s| {
        agree(s, values(w, settings))
    });
    caption(
        w,
        body,
        "Choose desk, mobile, repaired or held-out. Limits accept max, min or range. Use peak, minimum or last. Give hard or statistical bounds and describe how you obtained them. A solver residual is a prediction only.",
    );
    caption(
        w,
        body,
        "Mobile uses a desk run and its saved drawing. Repeat on the same surface after exchanging only the left pod. The held-out run takes the repaired comparison as its input. Give a predicted interval for moving trials.",
    );
    for mode in Mode::ALL {
        show(
            w,
            body,
            v,
            match mode {
                Mode::Desk => "Desk outcomes",
                Mode::Mobile => "Mobile outcomes",
                Mode::Repaired => "Repaired outcomes",
                Mode::HeldOut => "Held-out outcomes",
            },
            move |_, s| overview(s, mode),
        )
    }
    let [agreed, run] = fields(
        w,
        body,
        [("Open plan", "", 145.), ("Open measured run", "", 145.)],
    );
    show(
        w,
        body,
        v,
        "Revision, procedure and decisive observation",
        move |w, s| {
            let [id, run] = values(w, [agreed, run]);
            if id.is_empty() && run.is_empty() {
                return build(s, "Current assembly".into()).map(|b| b.details());
            }
            inspect(s, &id, &run)
        },
    );
    let row = look::wrap_row(w, body);
    action(
        w,
        row,
        v,
        "Compare earlier trial to new limit",
        move |w, s| reconsider(s, &string(w, agreed), &string(w, run)),
    );
    section(
        w,
        body,
        v,
        "Inspect acceptance evidence",
        move |w, panel, v| {
            for (index, title) in [
                "Frozen requirement",
                "Prediction and uncertainty",
                "Measurement and uncertainty",
                "Physical decision",
            ]
            .into_iter()
            .enumerate()
            {
                show(w, panel, v, title, move |w, s| {
                    let [mut id, chosen] = values(w, [agreed, run]);
                    if id.is_empty() && !chosen.is_empty() {
                        id = observation(s, &chosen)?.1.id;
                    }
                    let record = dossier::Dossier::open(s, &id)?;
                    match index {
                        0 => Ok(record.requirement()),
                        1 => Ok(record.prediction()),
                        2 => record.measurements(&chosen),
                        _ => Ok(record.decision()),
                    }
                });
            }
        },
    );
    changes(w, body, v, agreed, run);
    capability::controls(w, body, v);
    components::controls(w, body, v);
    saved_trace(w, body, v, agreed, run);
    interval(w, body, v, agreed);
    show(w, body, v, "Acceptance and independence", |_, s| {
        review(s).map(|r| r.text())
    });
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    section(w, parent, v, "Acceptance", editor)
}

// Session-local state has no serialized representation. A view rebuild, a
// project change or loss of focus never resumes or starts a measurement.
#[derive(Clone, PartialEq, Eq)]
struct Scope {
    project: String,
    key: Link,
    inputs: [String; 5],
}
struct Interval {
    scope: Scope,
    device: super::devices::leases::Measurement,
    began: Instant,
    stopped: Option<u64>,
}
fn samples(text: &str) -> Result<Vec<Sample>, String> {
    text.split(';')
        .map(|row| {
            let fields = row.split_whitespace().collect::<Vec<_>>();
            let [at, v, b] = fields.as_slice() else {
                return Err("Each row needs elapsed ns, value and absolute uncertainty.".into());
            };
            Ok(Sample {
                ns: at.parse().map_err(|_| "Give elapsed time in whole ns.")?,
                value: forms::number(v)?,
                error: forms::number(b)?,
            })
        })
        .collect()
}
/// Pin both the members present at measurement and the complete fitted
/// configuration. An added module is also a change.
fn same_configuration(s: &Session, p: &Plan) -> Result<(), String> {
    let now = build(s, p.build.configuration.clone())?;
    if now.units != p.build.units
        || now.firmware != p.build.firmware
        || now.inputs != p.build.inputs
    {
        return Err("The built configuration changed. Freeze new criteria.".into());
    }
    Ok(())
}

fn scope(
    w: &mut World,
    s: &Session,
    id: NodeIdx,
    fields: [NodeIdx; 5],
) -> Result<(Scope, Plan), String> {
    let (p, key) = plan(s, &string(w, id))?;
    p.build.current(s)?;
    sequence::ready(s, &p)?;
    if correction::same_limit(s, &p)? {
        correction::required(s, &p)?;
    }
    same_configuration(s, &p)?;
    let inputs = values(w, fields);
    name(&inputs[0])?;
    if s.bytes_of(&Run::path(&inputs[0])).is_some() {
        return Err("Choose a fresh run name.".into());
    }
    for (field, v) in [
        "run",
        "operator",
        "dated session",
        "instrument",
        "actual conditions",
    ]
    .into_iter()
    .zip(&inputs)
    {
        label(field, v)?
    }
    Ok((
        Scope {
            project: s.project().0.clone(),
            key,
            inputs,
        },
        p,
    ))
}
fn interval(w: &mut World, body: NodeIdx, v: &Rc<Castle>, id: NodeIdx) {
    caption(
        w,
        body,
        "Select a frozen plan in Open plan. Enter the actual conditions before timing. Stop the interval before recording the instrument readings. Nothing here activates a device.",
    );
    let fields = fields(
        w,
        body,
        [
            ("New measured run", "", 150.),
            ("Operator", "", 150.),
            ("Session date and time", "", 185.),
            ("Measurement instrument", "", 170.),
            ("Actual conditions", "", 260.),
        ],
    );
    let row = look::wrap_row(w, body);
    let pending = Rc::new(RefCell::new(None::<Interval>));
    let state = pending.clone();
    let item = v.item;
    action(w, row, v, "Start acceptance interval", move |w, s| {
        if state.borrow().is_some() {
            return Err("Record or discard the pending interval first.".into());
        }
        let (p, _) = plan(s, &string(w, id))?;
        let device = readiness(w, item, s, &p)?.begin()?;
        let (scope, p) = scope(w, s, id, fields)?;
        *state.borrow_mut() = Some(Interval {
            scope,
            device,
            began: Instant::now(),
            stopped: None,
        });
        Ok(format!("Timing {} · {}", p.id, p.procedure))
    });
    let state = pending.clone();
    action(w, row, v, "Stop acceptance interval", move |w, s| {
        let mut state = state.borrow_mut();
        let a = state.as_mut().ok_or("No timing interval is open.")?;
        if a.stopped.is_some() {
            return Err("Already stopped. Record or discard this interval.".into());
        }
        // Stop first. A refusal can't be cured by extending a timed run,
        // reconnecting the instrument or entering a new operator later.
        let elapsed = a.began.elapsed().as_nanos();
        let stopped = (|| -> Result<u64, String> {
            if !a.device.permitted() {
                return Err("The instrument disconnected or recording permission ended.".into());
            }
            let (current, p) = scope(w, s, id, fields)?;
            if current != a.scope {
                return Err(
                    "The plan, operator or conditions changed during this interval.".into(),
                );
            }
            readiness(w, item, s, &p)?;
            u64::try_from(elapsed).map_err(|_| "Interval exceeds the timer range.".into())
        })();
        match stopped {
            Ok(ns) => {
                a.stopped = Some(ns);
                Ok(format!(
                    "Stopped after {ns} ns. Record the trace or discard this interval."
                ))
            }
            Err(why) => {
                state.take();
                Ok(format!(
                    "Unrun · discarded the incomplete interval. {why} Start a fresh run."
                ))
            }
        }
    });
    let state = pending.clone();
    action(w, row, v, "Discard acceptance interval", move |_, _| {
        state.borrow_mut().take();
        Ok("Discarded the timing interval. No observation saved.".into())
    });
    let raw = forms::input(
        w,
        row,
        "Trace rows · ns value ±bound, separated by semicolons",
        "",
        360.,
    );
    let state = pending.clone();
    action(w, row, v, "Record acceptance trace", move |w, s| {
        let (scope, _) = scope(w, s, id, fields)?;
        let mut state = state.borrow_mut();
        let interval = state
            .as_ref()
            .ok_or("Start and stop a fresh interval first.")?;
        if scope != interval.scope {
            return Err(
                "Restore the plan, operator and conditions from the beginning of the interval."
                    .into(),
            );
        }
        let duration_ns = interval.stopped.ok_or("Stop this interval first.")?;
        if !interval.device.recordable() {
            return Err("Recording permission ended. Discard this interval.".into());
        }
        let [id, operator, recorded, instrument, actual] = scope.inputs;
        let r = Run {
            id,
            operator,
            recorded,
            instrument,
            actual,
            duration_ns,
            plan: scope.key,
            trace: samples(&string(w, raw))?,
        };
        let text = record(s, &r)?;
        state.take();
        Ok(text)
    });
    show(w, body, v, "Interval", move |_, s| {
        let mut state = pending.borrow_mut();
        if state.as_ref().is_some_and(|a| {
            a.scope.project != s.project().0
                || !a.device.recordable()
                || (a.stopped.is_none() && !a.device.permitted())
        }) {
            state.take();
            return Ok("Unrun · instrument or permission changed. Start a fresh interval.".into());
        }
        Ok(match state.as_ref() {
            None => "Idle".into(),
            Some(a) => format!(
                "{} · {} · {}",
                a.scope.key.id,
                a.scope.inputs[0],
                a.stopped
                    .map_or_else(|| "timing".to_owned(), |ns| format!("stopped · {ns} ns"))
            ),
        })
    });
}

fn readiness(
    w: &World,
    item: lince_content::vocab::ItemId,
    s: &Session,
    p: &Plan,
) -> Result<super::devices::leases::Instrument, String> {
    let live = || -> Result<super::devices::leases::Instrument, String> {
        let (seat, u) = p.build.unit(&p.sensor)?;
        let m = system::module_in(s, seat)
            .map_err(|_| format!("Bind installed sensor {} at {seat} in Devices.", p.sensor))?;
        let b = m
            .binding
            .ok_or_else(|| format!("Missing measurement device {} at {seat}.", p.sensor))?;
        if b.unit != u.serial || b.installation != Some((u.installed, u.exchange)) {
            return Err(format!("Rebind the measured installation of {}.", p.sensor));
        }
        super::devices::acceptance_input(
            w,
            item,
            s.project(),
            &b,
            u.calibration.as_deref().ok_or("Missing calibration.")?,
        )
    };
    let mut unavailable = vec![];
    let input = live();
    if let Err(e) = &input {
        unavailable.push(e.clone())
    }
    if let Some(job) = p.prediction.as_ref().and_then(|m| m.solver.as_deref())
        && !s.has(job)
    {
        let why = s
            .capabilities()
            .iter()
            .find(|c| c.id == job)
            .and_then(|c| c.reason.as_deref())
            .unwrap_or("not offered on this installation");
        unavailable.push(format!("Missing solver {job} · {why}"))
    }
    if let Some(guard) = &p.safety
        && let Err(e) = guard.current(s, p)
    {
        unavailable.push(e)
    }
    if let Err(e) = p.build.current(s) {
        unavailable.push(e)
    }
    if unavailable.is_empty() {
        input
    } else {
        Err(unavailable.join("\n"))
    }
}

fn saved_trace(w: &mut World, body: NodeIdx, v: &Rc<Castle>, agreed: NodeIdx, run: NodeIdx) {
    let [index, input] = fields(
        w,
        body,
        [
            ("Sample number", "1", 100.),
            ("Source member or number", "1", 235.),
        ],
    );
    show(
        w,
        body,
        v,
        "Archived sample and input revision",
        move |w, s| {
            let id = string(w, run);
            if id.is_empty() {
                return Ok(
                    "Select a measured run to browse the trace and source revisions.".into(),
                );
            }
            let (r, p) = observation(s, &id)?;
            let i = string(w, index)
                .parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1));
            let point = i
                .and_then(|i| r.trace.get(i))
                .ok_or_else(|| format!("Choose sample 1–{}.", r.trace.len()))?;
            let inputs = &p.build.inputs;
            let source = string(w, input);
            let (path, digest) = source
                .parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| inputs.iter().nth(i))
                .or_else(|| inputs.get_key_value(&source))
                .ok_or_else(|| format!("Choose source 1–{} or its member path.", inputs.len()))?;
            let status = match s.sources().get(path) {
                Some(v) if &v.digest == digest => "same bytes in this package",
                Some(_) => "source revised since the trial",
                None => "source absent on this installation",
            };
            Ok(format!(
                "{} samples · {} ns · {} ± {} {} · {} · plan {}\n{} inputs · {path} · {digest} · {status}",
                r.trace.len(),
                point.ns,
                point.value,
                point.error,
                p.rule.unit,
                p.sensor,
                r.plan.digest,
                inputs.len()
            ))
        },
    );
    let item = v.item;
    let row = look::wrap_row(w, body);
    action(w, row, v, "Check new trial availability", move |w, s| {
        let (p, _) = plan(s, &string(w, agreed))?;
        readiness(w, item, s, &p)?;
        Ok("Measurement session and requested solver available. No interval started.".into())
    })
}

fn reconcile(s: &Session, p: &Plan) -> Result<(Vec<String>, Vec<String>), String> {
    let accepted = delivery::accepted::read(s)?.ok_or("No accepted delivery in this project.")?;
    let mut lines = vec![format!(
        "{} · release {} · built revision {}",
        accepted.target, accepted.revision.0, p.build.revision
    )];
    let mut blocks = vec![];
    for f in &accepted.files {
        if s.sources()
            .get(&f.path)
            .is_none_or(|v| v.digest != f.sha256)
            || p.build.inputs.get(&f.path) != Some(&f.sha256)
        {
            blocks.push(format!(
                "{} differs from the accepted output at the trial or today.",
                f.path
            ));
        }
    }
    for (path, hash) in &accepted.sources {
        let at = p.build.inputs.get(path);
        if at == Some(hash) {
            continue;
        }
        if matches!(
            path.as_str(),
            scene::PATH | lince_ailuros_project::service::PATH | "bench/devices.json"
        ) {
            lines.push(format!(
                "{path} · installation or calibration revision differs. Check the fitted serials."
            ));
        } else if at.is_some() || s.sources().get(path).is_none_or(|s| &s.digest != hash) {
            blocks.push(format!("{path} · changed or missing design source"))
        }
    }
    for (slot, u) in &p.build.units {
        let current = s
            .scene()
            .placements
            .iter()
            .find(|(k, _)| k.to_string() == *slot)
            .and_then(|(_, p)| p.installed());
        let now = current.map(|i| i.unit.to_string());
        lines.push(format!(
            "{} · {} · {} measured · {} now",
            slot,
            u.design,
            u.serial,
            now.as_deref().unwrap_or("empty")
        ));
    }
    Ok((lines, blocks))
}
fn changes(w: &mut World, body: NodeIdx, v: &Rc<Castle>, agreed: NodeIdx, run: NodeIdx) {
    let panel = super::group(w, body, "As built and corrected");
    show(
        w,
        panel,
        v,
        "Measured configuration against accepted delivery",
        move |w, s| {
            let id = string(w, run);
            if id.is_empty() {
                return Ok("Open a measured run to compare it with the release.".into());
            }
            let (_, p) = observation(s, &id)?;
            let (mut lines, blocks) = reconcile(s, &p)?;
            lines.extend(blocks);
            if let Some(note) = correction::required(s, &p)? {
                lines.push(note)
            }
            Ok(lines.join("\n"))
        },
    );
    caption(
        w,
        panel,
        "Open a failed run. Identify the input and proposed change before editing it. Freeze a new plan with the earlier plan ID, rerun the affected checks, then repeat the trial. Review the original miss at any time.",
    );
    let [id, path, change, checks] = fields(
        w,
        panel,
        [
            ("Correction name", "", 145.),
            ("Source member to change", "", 240.),
            ("Proposed correction", "", 260.),
            ("Additional check IDs, comma separated", "", 220.),
        ],
    );
    let row = look::wrap_row(w, panel);
    action(w, row, v, "Propose correction", move |w, s| {
        correction::propose(
            s,
            &string(w, id),
            &string(w, run),
            string(w, path),
            string(w, change),
            &string(w, checks),
        )
    });
    action(w, row, v, "Rerun affected checks", move |w, s| {
        correction::recheck(s, &string(w, id), &string(w, agreed))
    });
    show(w, panel, v, "Corrections and repeat checks", |_, s| {
        Ok(format!(
            "Proposals {} · rechecked plans {}",
            ids(s, correction::PROPOSALS).collect::<Vec<_>>().join(", "),
            ids(s, correction::CHECKS).collect::<Vec<_>>().join(", ")
        ))
    })
}
