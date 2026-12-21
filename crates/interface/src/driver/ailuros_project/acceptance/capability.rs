//! A second builder can attest to the steps that only a person can observe.
//! Claims about a unit, workload, exchange or revision are checked against
//! recorded project data independently of that attestation.
use super::*;
use lince_ailuros_package::Role;
use lince_ailuros_project::{check::Status, stock};
use serde::{Deserialize, Serialize};

const ROOT: &str = "evidence/reproduction/";
const SCHEMA: &str = "ailuros.independent-repair/1";
const REPORT: &str = "ailuros.capability/1";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rebuild {
    id: String,
    installation: String,
    builder: String,
    original: String,
    old_head: String,
    held: String,
    firmware: String,
    repair: String,
    work: String,
    projection: Option<[String; 2]>,
    attestations: Vec<String>,
    pins: Pins,
}
const EVENTS: [&str; 7] = [
    "clean",
    "offline",
    "no-activation",
    "power-off",
    "drawing-reopened",
    "ordinary-input",
    "services-restored",
];
fn original(s: &Session, id: &str, mode: Mode) -> Result<(Run, Plan), String> {
    let (r, p) = observation(s, id)?;
    if p.mode != mode || decide(&p, Some(&r)).status != Status::Passed {
        return Err(format!(
            "Choose a passing {} observation for {id}.",
            mode.label()
        ));
    }
    sequence::matched(s, &p)?;
    Ok((r, p))
}
fn parent(s: &Session, p: &Plan, mode: Mode) -> Result<(Run, Plan), String> {
    original(
        s,
        &p.repeat.as_ref().ok_or("Missing earlier run.")?.previous.id,
        mode,
    )
}
fn release(s: &Session) -> Result<delivery::accepted::Record, String> {
    let record = delivery::accepted::read(s)?
        .ok_or("Accept the manufacturing delivery before recording a build.")?;
    if record.files.is_empty()
        || record.files.iter().any(|f| {
            s.sources()
                .get(&f.path)
                .is_none_or(|src| src.digest != f.sha256)
        })
    {
        return Err("Restore the accepted manufacturing outputs before comparing the build.".into());
    }
    Ok(record)
}
struct Verified {
    pins: Pins,
    independence: Vec<String>,
    open: Vec<String>,
}

fn verified(s: &Session, r: &Rebuild) -> Result<Verified, String> {
    name(&r.id)?;
    for (field, v) in [
        ("a clean installation", &r.installation),
        ("the independent builder", &r.builder),
        ("the repair and requalification", &r.repair),
        ("observed drawing recovery", &r.work),
    ] {
        label(field, v)?
    }
    let mut unique = std::collections::BTreeSet::new();
    for word in &r.attestations {
        if (!EVENTS.contains(&word.as_str()) && word != "travel-interlock")
            || !unique.insert(word.as_str())
        {
            return Err(format!("Review the unknown or repeated observation · {word}"));
        }
    }
    for event in EVENTS {
        if !r.attestations.iter().any(|v| v == event) {
            return Err(format!("Missing builder observation · {event}"));
        }
    }
    let (first, a) = original(s, &r.original, Mode::Repaired)?;
    let (held, h) = original(s, &r.held, Mode::HeldOut)?;
    let (repeat, repaired) = parent(s, &h, Mode::Repaired)?;
    let (mobile, course) = parent(s, &repaired, Mode::Mobile)?;
    let (desk, at) = parent(s, &course, Mode::Desk)?;
    let (earlier, head) = original(s, &r.old_head, Mode::Desk)?;
    if first.operator == r.builder
        || [&held, &repeat, &mobile, &desk, &earlier]
            .iter()
            .any(|run| run.operator != r.builder)
    {
        return Err(
            "Choose a different builder and their own desk, travel, repair and held-out trials."
                .into(),
        );
    }
    let left = |p: &Plan| {
        p.repeat
            .as_ref()
            .and_then(|t| p.build.units.get(&t.left))
            .map(|v| v.serial.clone())
    };
    let drawing = |plan: &Plan| plan.repeat.as_ref()
        .and_then(|pair| plan.build.inputs.get(&pair.drawing))
        .cloned();
    if left(&a) == left(&repaired)
        || drawing(&a).is_none()
        || drawing(&a) != drawing(&repaired)
        || a.rule != repaired.rule
        || a.procedure != repaired.procedure
        || a.course != repaired.course
        || a.workload != repaired.workload
        || a.surface != repaired.surface
    {
        return Err(
            "Repeat the original drawing, course, workload, surface and measurement procedure with a different replacement pod."
                .into(),
        );
    }
    let (seat, was) = head.build.unit(&head.sensor)?;
    let (station, now) = at.build.unit(&at.sensor)?;
    if seat != station
        || now.serial == was.serial
        || was.exchange.checked_add(1) != Some(now.exchange)
        || at.workload != head.workload
    {
        return Err(
            "Use the readings either side of the powered-down head exchange at one placement."
                .into(),
        );
    }
    let (slot, placed) = s
        .scene()
        .placements
        .iter()
        .find(|(k, _)| k.to_string() == seat)
        .ok_or("Find the head placement in the assembly.")?;
    if !placed
        .service
        .earlier
        .iter()
        .any(|u| u.unit.to_string() == was.serial && u.from == was.installed)
        || s.service_phase(*slot).map_err(|e| e.to_string())?
            != Some(lince_ailuros_project::service::Phase::Returned)
    {
        return Err("Finish the observed head exchange in Physical units.".into());
    }
    // Reconciliation deliberately allows historical installations to be
    // inspected. A new capability claim must still describe the assembly
    // and firmware that actually passed the held-out trial.
    h.build.current(s)?;
    same_configuration(s, &h)?;
    sequence::ready(s, &h)?;
    let release = release(s)?;
    let (_, blocks) = reconcile(s, &h)?;
    if !blocks.is_empty() {
        return Err(blocks.join("\n"));
    }
    let recovered = lince_ailuros_project::firmware_records::read_installation(
        &r.firmware, s.bytes_of(&r.firmware).ok_or("Open the recovery installation record.")?
    ).map_err(|e|e.to_string())?;
    if recovered.project != h.build.project
        || recovered.started.as_deref().is_none_or(|line| line.trim().is_empty())
        || h.build.inputs.get(&r.firmware) != s.sources().get(&r.firmware).map(|f|&f.digest)
        || !repaired.build.firmware.contains_key(&r.firmware)
        || !h.build.firmware.contains_key(&r.firmware)
        || course.build.inputs.get(&r.firmware) == repaired.build.inputs.get(&r.firmware)
    {
        return Err(
            "Identify the newly installed recovery firmware record for the repeated repair.".into(),
        );
    }
    let mut checked = review(s)?;
    if !checked.open.is_empty() {
        return Err(checked.text());
    }
    let keys = &mut checked.inputs;
    if let Some(pair) = &r.projection {
        let mut surfaces = std::collections::BTreeSet::new();
        for id in pair {
            let (trial, p) = original(s, id, Mode::Desk)?;
            if trial.operator != r.builder || trial.trace.len() < 3 || !surfaces.insert(p.surface) {
                return Err("Supply independent three-target observations for two surfaces.".into());
            }
        }
        if !r.attestations.iter().any(|v| v == "travel-interlock") {
            return Err("Confirm that travel disabled projected input.".into());
        }
    }
    keys.insert(delivery::accepted::RECORD.into());
    keys.insert(lince_ailuros_project::service::PATH.into());
    keys.insert(r.firmware.clone());
    keys.extend(release.files.into_iter().map(|f| f.path));
    keys.extend(h.build.inputs.keys().cloned());
    if let Some(guard) = &h.safety {
        keys.extend(guard.pins.keys().cloned());
    }
    keys.extend(
        s.sources()
            .keys()
            .filter(|path| {
                path.starts_with(correction::PROPOSALS) || path.starts_with(correction::CHECKS)
            })
            .cloned(),
    );
    let pins = keys
        .iter()
        .map(|path| {
            Ok((
                path.clone(),
                s.sources()
                    .get(path)
                    .ok_or_else(|| format!("Missing {path}"))?
                    .digest
                    .clone(),
            ))
        })
        .collect::<Result<Pins, String>>()?;
    let pair = repaired
        .repeat
        .as_ref()
        .ok_or("Missing the replacement placement.")?;
    let serial = |p: &Plan| {
        p.build
            .units
            .get(&pair.left)
            .map(|u| u.serial.clone())
            .ok_or_else(|| "Missing the left pod.".to_owned())
    };
    let independence = vec![
        format!(
            "{} · installation {} · builder {} · delivery {}",
            r.id, r.installation, r.builder, release.digest
        ),
        format!(
            "Builder observations · {} · {} · {}",
            r.attestations.join(", "),
            r.work,
            r.repair
        ),
        format!(
            "Earlier repair {} · before head exchange {} · desk {} · mobile {} · repair {} · held-out repeat {}",
            r.original, r.old_head, desk.id, mobile.id, repeat.id, r.held
        ),
        format!(
            "Replaced {} at {} with {} · recovered firmware {}",
            serial(&course)?,
            pair.left,
            serial(&repaired)?,
            r.firmware
        ),
        format!(
            "Projection · {}",
            r.projection
                .as_ref()
                .map_or_else(|| "untested".into(), |p| p.join(", "))
        ),
        format!(
            "Reviewed dependency decisions · {}",
            s.verified_review().items().join(", ")
        ),
    ];
    Ok(Verified {
        pins,
        independence,
        open: checked.open,
    })
}
fn keep_repair(
    s: &mut Session,
    [
        id,
        builder,
        installation,
        original,
        old_head,
        held,
        firmware,
        repair,
        work,
        projection,
        events,
    ]: [String; 11],
) -> Result<String, String> {
    let mut r = Rebuild {
        id,
        builder,
        installation,
        original,
        old_head,
        held,
        firmware,
        repair,
        work,
        projection: if projection.is_empty() {
            None
        } else {
            Some(
                projection
                    .split(',')
                    .map(|p| p.trim().to_owned())
                    .collect::<Vec<_>>()
                    .try_into()
                    .map_err(|_| "Give two stationary registration run names.")?,
            )
        },
        attestations: events.split_whitespace().map(str::to_string).collect(),
        pins: Pins::new(),
    };
    r.pins = verified(s, &r)?.pins;
    let path = format!("{ROOT}{}.json", r.id);
    keep(s, &path, SCHEMA, Role::Evidence, &r)?;
    Ok(format!("Retained independent repair evidence in {path}"))
}

#[derive(Serialize, Deserialize)]
struct Report {
    schema: String,
    revision: String,
    software: Vec<String>,
    simulations: Vec<String>,
    manufactured: Vec<String>,
    observations: Vec<String>,
    independence: Vec<String>,
    open: Vec<String>,
}
impl Report {
    fn text(&self) -> String {
        let mut lines = vec![format!("Capability report · {}", self.revision)];
        for (heading, entries) in [
            ("Software checks", &self.software),
            ("Predictions and simulations", &self.simulations),
            ("Manufactured parts", &self.manufactured),
            ("Physical observations", &self.observations),
            ("Independent reproduction", &self.independence),
            ("Open claims", &self.open),
        ] {
            lines.push(format!(
                "{heading} · {}",
                if entries.is_empty() {
                    "none recorded".into()
                } else {
                    entries.join("\n")
                }
            ))
        }
        lines.join("\n")
    }
}
fn compile_report(s: &Session, id: &str) -> Result<(Report, Vec<String>), String> {
    name(id)?;
    let path = format!("{ROOT}{id}.json");
    let (r, _) = read::<Rebuild>(s, &path, SCHEMA, Role::Evidence)?;
    let Verified {
        mut pins,
        independence,
        mut open,
    } = verified(s, &r)?;
    if r.id != id || pins != r.pins {
        return Err(
            "Revisit the independent repair after a change to its evidence, release or inventory."
                .into(),
        );
    }
    let sw = s.check(None).map_err(|e| e.to_string())?;
    let mut checks = std::collections::BTreeSet::new();
    for finding in &sw.findings {
        let status = sw.status_of(finding.check()).unwrap_or(Status::Unrun);
        checks.insert(format!("{} · {}", finding.check(), status.id()));
    }
    let mut simulations = vec![];
    let mut observations = vec![];
    pins.insert(path.clone(), s.sources()[&path].digest.clone());
    for id in ids(s, RUNS) {
        let (trial, p) = observation(s, id)?;
        let d = decide(&p, Some(&trial));
        observations.push(format!(
            "{id} · {} · {} · {} · {} · {} · {}",
            p.mode.label(),
            p.sensor,
            p.rule.quantity,
            d.summary(&p),
            correction::deviations(&p, &d),
            Run::path(id)
        ));
        if let Some(m) = &p.prediction {
            simulations.push(format!(
                "{} · {}…{} {} · {} · {}",
                p.id,
                m.interval[0],
                m.interval[1],
                p.rule.unit,
                m.source,
                m.basis.word()
            ))
        }
        if let Some(g) = p.safety {
            for (fault, path) in &g.simulation {
                let pin = g.pins.get(path).ok_or_else(|| format!("Missing evidence for {fault} · {path}"))?;
                simulations.push(format!("{id} · {fault} · {path} at {pin}"))
            }
            let missing = g.unobserved_stops();
            if !missing.is_empty() {
                open.push(format!("{id} · no stop observation recorded for {}", missing.join(", ")));
            }
            for f in &g.physical {
                let pin = g.pins.get(&f.path).ok_or_else(|| format!("Missing stop evidence for {} · {}", f.cause, f.path))?;
                observations.push(format!("{id} · {} · {} · {} at {pin} · {}", f.cause, f.kind, f.path, f.conclusion))
            }
        }
    }
    let record = stock::Record::read(s.bytes_of(stock::PATH)).map_err(|e| e.to_string())?;
    let mut manufactured = vec![];
    for item in record.cuts {
        manufactured.push(format!(
            "{} · {} · lot {} · {} g · {}",
            item.region,
            item.part_digest,
            item.product,
            item.product_g,
            stock::PATH
        ));
        pins.insert(stock::PATH.into(), s.sources()[stock::PATH].digest.clone());
    }
    if manufactured.is_empty() {
        open.push(
            "No manufactured lot recorded. Delivery files describe intended parts only.".into(),
        )
    }
    pins.extend(
        sw.read
            .into_iter()
            .filter(|(p, _)| !p.ends_with(".capabilities.json")),
    );
    let report = Report {
        schema: REPORT.into(),
        revision: delivery::revision(s).0,
        software: checks.into_iter().collect(),
        simulations,
        manufactured,
        observations,
        independence,
        open,
    };
    Ok((report, pins.into_keys().collect()))
}

fn destination(id: &str) -> String {
    format!("release/{id}.capabilities.json")
}
fn publish(s: &mut Session, id: &str) -> Result<String, String> {
    let (report, inputs) = compile_report(s, id)?;
    let path = destination(id);
    if s.bytes_of(&path).is_some() {
        return Err("Preserve the published report and select a new reproduction.".into());
    }
    s.stage_derived(
        &path,
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
        inputs,
        "ailuros-acceptance/1".into(),
    )
    .map_err(|e| e.to_string())?;
    Ok(format!("Published in the project at {path}"))
}

fn saved(s: &Session, id: &str) -> Result<String, String> {
    let path = destination(id);
    let Some(bytes) = s.bytes_of(&path) else {
        return Ok(format!(
            "Independent repairs · {}",
            ids(s, ROOT).collect::<Vec<_>>().join(", ")
        ));
    };
    let report: Report = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if report.schema != REPORT {
        return Err("Unsupported capability report.".into());
    }
    let inspected = lince_ailuros_project::session::revision_except(
        s.project(),
        s.entry(),
        s.sources(),
        Some(&path),
    );
    if inspected.0 != report.revision || s.stale_derivations().contains_key(&path) {
        return Ok(format!(
            "Earlier revision · review the changed project before using this report.\n{}",
            report.text()
        ));
    }
    Ok(report.text())
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    section(
        w,
        parent,
        v,
        "Independent repair and capability report",
        |w, body, v| {
            caption(
                w,
                body,
                "Reproduce the full sequence with another builder on a clean installation. Give the original builder’s repair run, your desk run before the head exchange and your held-out run after repair. The other runs follow their recorded links.",
            );
            caption(
                w,
                body,
                "Record only actions observed by the independent builder. Enter the applicable words clean offline no-activation power-off drawing-reopened ordinary-input services-restored. Offline means no vendor account or vendor service. Include travel-interlock if projection was tested.",
            );
            let f = fields(
                w,
                body,
                [
                    ("Reproduction name", "", 145.),
                    ("Second builder", "", 145.),
                    ("Clean installation ID", "", 170.),
                    ("First builder’s repair run", "", 175.),
                    ("Before head exchange", "", 160.),
                    ("Held-out run", "", 150.),
                    ("Firmware installation member", "", 240.),
                    ("Replacement and firmware recovery", "", 255.),
                    ("Work resumed and drawing verified", "", 260.),
                    ("Projection runs on two surfaces, if available", "", 250.),
                    ("Observed actions", "", 300.),
                ],
            );
            let row = look::wrap_row(w, body);
            action(w, row, v, "Record independent repair", move |w, s| {
                keep_repair(s, values(w, f))
            });
            action(w, row, v, "Preview capability report", move |w, s| {
                compile_report(s, &string(w, f[0])).map(|(r, _)| r.text())
            });
            action(w, row, v, "Publish capability report", move |w, s| {
                let id = string(w, f[0]);
                publish(s, &id)
            });
            show(w, body, v, "Saved capability report", move |w, s| {
                let id = string(w, f[0]);
                saved(s, &id)
            });
        },
    )
}

#[cfg(test)]
mod reproduction;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_repair_needs_real_runs_and_separates_report_sections() {
        use lince_ailuros_project::session::Seed;
        let (mut s, _) = Session::new_project("Repair", Seed::Assembly).unwrap();
        let fields = |observed: String| [
            "another".into(), "Sam".into(), "clean-2".into(), "first".into(),
            "before".into(), "reserved".into(), "firmware/head/installation.json".into(),
            "left pod replaced".into(), "drawing reopened".into(), String::new(), observed,
        ];
        let short = EVENTS[1..].join(" ");
        assert!(keep_repair(&mut s, fields(short)).unwrap_err().contains("clean"));
        let events = EVENTS.join(" ");
        let duplicate = format!("{events} offline");
        assert!(keep_repair(&mut s, fields(duplicate)).unwrap_err().contains("repeated"));
        assert!(keep_repair(&mut s, fields(events)).is_err(), "no measured runs");
        assert!(s.bytes_of("evidence/reproduction/another.json").is_none());
        assert!(compile_report(&s, "another").is_err());

        let report = Report {
            schema: REPORT.into(), revision: "build-8".into(),
            software: vec!["recipe checked".into()],
            simulations: vec!["calculated 9.2 J".into()],
            manufactured: vec!["identified lot 8".into()],
            observations: vec![], independence: vec!["projection untested".into()],
            open: vec!["missing trip".into()],
        };
        let bytes = serde_json::to_vec(&report).unwrap();
        let kept: Report = serde_json::from_slice(&bytes).unwrap();
        let text = kept.text();
        assert!(text.contains("Software checks · recipe checked"));
        assert!(text.contains("Predictions and simulations · calculated 9.2 J"));
        assert!(text.contains("Manufactured parts · identified lot 8"));
        assert!(text.contains("Physical observations · none recorded"));
        assert!(text.contains("Independent reproduction · projection untested"));
        assert!(text.contains("Open claims · missing trip"));
    }
}
