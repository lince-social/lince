//! Operator-entered physical traces are immutable evidence. A simulated
//! trajectory, an HIL capture or a saved request can never be promoted to
//! a measured stop. Keep failures and automatic restarts visible.
use super::*;
use crate::driver::ailuros_project::{caption, project, studies};
use lince_ailuros_package::Role;
use lince_ailuros_project::{acceptance::Limit, check::Status};

const ROOT: &str = "evidence/stopping/";
const SCHEMA: &str = "ailuros.measured-stop/1";
const CONDITIONS: [&str; 8] = [
    "expiry",
    "stale",
    "link",
    "unknown",
    "conflict",
    "local",
    "withdraw",
    "calibration",
];
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Sample {
    ns: u64,
    travel_mm: f64,
    speed_mm_s: f64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    schema: String,
    id: String,
    controller: String,
    inputs: Inputs,
    slots: [String; 2],
    units: [String; 2],
    firmware: String,
    kind: String,
    condition: String,
    recorded: String,
    instrument: String,
    accuracy: [f64; 3],
    recovery: Option<u64>,
    samples: Vec<Sample>,
}
struct Decision {
    status: Status,
    summary: String,
    restarts: usize,
}
fn measurement(samples: &[Sample], accuracy: [f64; 3], braking_m: f64) -> Result<Decision, String> {
    let [mm, rate, rest] = accuracy;
    if !(3..=4096).contains(&samples.len())
        || samples[0].ns != 0
        || samples
            .windows(2)
            .any(|r| r[0].ns >= r[1].ns || r[0].travel_mm > r[1].travel_mm)
        || !samples
            .iter()
            .all(|v| v.travel_mm >= 0. && v.travel_mm.is_finite() && v.speed_mm_s.is_finite())
        || !accuracy.iter().all(|x| *x >= 0. && x.is_finite())
        || rest <= rate
        || !(braking_m > 0. && braking_m.is_finite())
    {
        return Err("Record at least three increasing sample times from the stop at zero, cumulative travel, speed and nonnegative errors. Resolution must be finer than the rest criterion.".into());
    }
    if samples[0].speed_mm_s.abs() - rate <= rest {
        return Err("The initial sample must show motion above uncertainty.".into());
    }
    let mut stopped = false;
    let mut consecutive = 0;
    let mut rest_at = None;
    let mut restarts = 0;
    for r in samples {
        if r.speed_mm_s.abs() + rate <= rest {
            consecutive += 1;
            if !stopped && consecutive >= 2 {
                stopped = true;
                rest_at = Some(r.ns)
            }
        } else {
            consecutive = 0;
            if stopped && r.speed_mm_s.abs() - rate > rest {
                restarts += 1;
                stopped = false
            }
        }
    }
    let end = samples.last().ok_or("Missing end of measurement.")?;
    let travel = end.travel_mm - samples[0].travel_mm;
    let range = ((travel - 2. * mm).max(0.), travel + 2. * mm);
    let status = if restarts > 0 {
        Status::Failed
    } else if !stopped || consecutive < 2 {
        Status::Inconclusive
    } else {
        Limit::AtMost(1000. * braking_m).decide(range)
    };
    Ok(Decision {
        status,
        restarts,
        summary: format!(
            "Measured travel [{:.5}, {:.5}] mm · rest confirmed {:?} ns · {restarts} observed restarts · {status:?}",
            range.0, range.1, rest_at
        ),
    })
}

fn recovery_evidence(
    samples: &[Sample],
    accuracy: [f64; 3],
    braking_m: f64,
    when: Option<u64>,
) -> Result<Decision, String> {
    let mut result = measurement(samples, accuracy, braking_m)?;
    let reason = match when {
        None => "Recovery was not recorded".to_owned(),
        Some(t) => {
            let count = samples.partition_point(|s| s.ns < t);
            if t == 0 || count >= samples.len() {
                return Err(
                    "Mark recovery after the stop and inside the measured interval.".into(),
                );
            }
            let quiet = |s: &Sample| s.speed_mm_s.abs() + accuracy[1] <= accuracy[2];
            let ended = count >= 2 && samples[count - 2..count].iter().all(quiet);
            let observed = &samples[count..];
            if ended && observed.len() >= 2 && observed.iter().all(quiet) {
                let travel = observed.last().unwrap().travel_mm - samples[count - 1].travel_mm;
                if travel <= 2. * accuracy[0] {
                    result.summary.push_str(&format!(
                        " · recovery at {t} ns · {} samples at rest after recovery",
                        observed.len()
                    ));
                    return Ok(result);
                }
                result.status = Status::Failed;
                "Travel increased beyond uncertainty after recovery".to_owned()
            } else {
                format!(
                    "Recovery at {t} ns needs confirmed rest before it and two or more quiet samples after it"
                )
            }
        }
    };
    if result.status == Status::Passed {
        result.status = Status::Inconclusive
    }
    result.summary.push_str(&format!(
        " · {reason} · recovery assessment {:?}",
        result.status
    ));
    Ok(result)
}

fn rows(text: &str) -> Result<Vec<Sample>, String> {
    text.split(';')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| {
            let parts = r.split_whitespace().collect::<Vec<_>>();
            let [t, x, v] = parts.as_slice() else {
                return Err("Each row needs ns, distance in mm and speed in mm/s.".into());
            };
            Ok(Sample {
                ns: t.parse().map_err(|_| "Time is in whole ns.")?,
                travel_mm: forms::number(x)?,
                speed_mm_s: forms::number(v)?,
            })
        })
        .collect()
}
fn active(s: &Session, key: &Key) -> Result<(Inputs, [String; 2], f64), String> {
    let plan = key.read::<Plan>(s)?;
    let mut inputs = key.inputs(s, [])?;
    let (m, _) = model(s, &plan, &mut inputs)?;
    p_limits(&plan, &m)?;
    for path in s
        .sources()
        .keys()
        .filter(|p| p.starts_with("firmware/") && !p.contains("/build/"))
    {
        inputs.add(s, path)?
    }
    Ok((inputs, m.rig.base.wheels, plan.protection[2]))
}
fn p_limits(p: &Plan, m: &Model) -> Result<(), String> {
    p.check(&m.c)?;
    p.limits(&m.rig, m.identity).map(|_| ())
}
impl Trial {
    fn label(&self) -> Result<String, String> {
        studies::name(&self.id)?;
        if self.schema != SCHEMA
            || !matches!(self.kind.as_str(), "restrained" | "floor")
            || !CONDITIONS.contains(&self.condition.as_str())
            || self.units[0] == self.units[1]
            || self.slots[0] == self.slots[1]
            || self
                .units
                .iter()
                .chain(&self.slots)
                .chain([&self.recorded, &self.firmware, &self.instrument])
                .any(|s| s.trim().is_empty() || s.len() > 160 || s.chars().any(char::is_control))
        {
            return Err("Choose restrained or floor and a stop condition. Identify both units, firmware revision, session and instrument.".into());
        }
        Ok(format!("{ROOT}{}.json", self.id))
    }
    fn units_match(&self, s: &Session) -> Result<(), String> {
        calibrated_pods(s, &self.slots, self.units.each_ref().map(String::as_str))
    }
    fn keep(
        s: &mut Session,
        key: &Key,
        [
            id,
            kind,
            condition,
            units,
            firmware,
            recorded,
            instrument,
            accuracy,
            trace,
            recovery,
        ]: [String; 10],
    ) -> Result<String, String> {
        let (inputs, slots, margin) = active(s, key)?;
        let units = units
            .split(',')
            .map(|s| s.trim().to_owned())
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "Enter left and right serials separated by a comma.")?;
        let entry = Self {
            schema: SCHEMA.into(),
            id,
            controller: key.id.clone(),
            inputs,
            slots,
            units,
            firmware,
            kind,
            condition,
            recorded,
            instrument,
            accuracy: forms::vector(&accuracy)?,
            recovery: if recovery.is_empty() {
                None
            } else {
                Some(
                    recovery
                        .parse()
                        .map_err(|_| "Use ns from the stop to recovery.")?,
                )
            },
            samples: rows(&trace)?,
        };
        let path = entry.label()?;
        entry.units_match(s)?;
        if s.bytes_of(&path).is_some() {
            return Err("Keep the earlier measurement and choose another trial name.".into());
        }
        let decision = recovery_evidence(&entry.samples, entry.accuracy, margin, entry.recovery)?;
        s.stage_source(
            &path,
            serde_json::to_vec(&entry).map_err(|e| e.to_string())?,
            Role::Evidence,
        )
        .map_err(|e| e.to_string())?;
        Ok(format!("Retained {path} · {}", decision.summary))
    }
}
fn decide(a: &Trial, b: &Trial, margin: f64) -> Result<String, String> {
    if a.kind != "restrained"
        || b.kind != "floor"
        || a.id == b.id
        || a.controller != b.controller
        || a.inputs != b.inputs
        || a.condition != b.condition
        || a.slots != b.slots
        || a.units != b.units
        || a.firmware != b.firmware
        || a.recorded == b.recorded
        || a.samples == b.samples
    {
        return Err("Identify separate restrained and floor sessions for the same configuration, units, controller revision and condition.".into());
    }
    let bench = recovery_evidence(&a.samples, a.accuracy, margin, a.recovery)?;
    let floor = recovery_evidence(&b.samples, b.accuracy, margin, b.recovery)?;
    let conclusion = if bench.restarts + floor.restarts > 0 {
        "Failed · observed restart after stop"
    } else if bench.status == Status::Passed && floor.status == Status::Passed {
        "Both measured intervals meet the limit with zero observed automatic restarts after recovery"
    } else {
        "Actual stopping within the limit is unproven"
    };
    Ok(format!(
        "{} · {:?} · {} · {}\nRestrained {} · {}\nFloor {} · {}\n{conclusion} · covers the recorded intervals only",
        a.condition,
        a.units,
        a.firmware,
        a.controller,
        a.recorded,
        bench.summary,
        b.recorded,
        floor.summary
    ))
}
fn read(s: &Session, key: &Key, names: &str) -> Result<String, String> {
    let (a, b) = names
        .split_once(',')
        .ok_or("Enter the restrained trial name and floor trial name separated by a comma.")?;
    let (now, slots, margin) = active(s, key)?;
    let get = |id: &str| -> Result<Trial, String> {
        studies::name(id)?;
        let path = format!("{ROOT}{id}.json");
        let src = s
            .sources()
            .get(&path)
            .filter(|e| e.role == Role::Evidence)
            .ok_or_else(|| format!("Missing physical trial {path}"))?;
        let t: Trial = studies::decode(&src.bytes)?;
        if t.label()? != path || t.inputs != now || t.controller != key.id || slots != t.slots {
            return Err(format!("Trial {id} belongs to a different configuration."));
        }
        t.units_match(s)?;
        Ok(t)
    };
    decide(&get(a.trim())?, &get(b.trim())?, margin)
}

pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, id: NodeIdx) {
    caption(
        w,
        panel,
        "Physical stop records · enter operator measurements separately for restrained and floor sessions. Use expiry, stale, link, unknown, conflict, calibration, local or withdraw for the condition. This record grants no activation.",
    );
    caption(
        w,
        panel,
        "Use installed and calibrated serials. Each row is ns since the stop, cumulative travel mm and speed mm/s. Separate rows with semicolons. Record recovery with no new enable. Require two samples at rest before and after it. Blank leaves recovery inconclusive.",
    );
    let row = look::wrap_row(w, panel);
    let inputs = [
        ("Trial name", "", 115.),
        ("Condition of test", "restrained", 125.),
        ("Stop cause", "expiry", 115.),
        ("Left, right serials", "", 170.),
        ("Installed firmware revision", "", 160.),
        ("Dated session", "", 145.),
        ("Instrument and calibration", "", 180.),
        ("±mm, ±mm/s, rest mm/s", "", 170.),
        ("Measured stop rows", "", 310.),
        ("Recovery ns", "", 125.),
    ]
    .map(|(name, value, width)| forms::input(w, row, name, value, width));
    let view = v.clone();
    look::button(w, row, "Keep measured stop", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open the assembly first.");
        };
        let result = Key::new(Controller::KIND, look::field_text(w, id).trim()).and_then(|key| {
            Trial::keep(
                &mut shared.session.borrow_mut(),
                &key,
                inputs.map(|i| look::field_text(w, i).trim().to_owned()),
            )
        });
        match result {
            Ok(summary) => {
                *shared.work.contents.borrow_mut() =
                    project::staged_contents(&shared.session.borrow());
                shared.changed(w);
                view.say(w, summary)
            }
            Err(e) => view.say(w, e),
        }
    });
    let names = forms::input(w, row, "Restrained, floor trials", "", 210.);
    let view = v.clone();
    look::button(w, row, "Compare measured stops", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open the assembly first.");
        };
        let result = Key::new(Controller::KIND, look::field_text(w, id).trim()).and_then(|key| {
            read(
                &shared.session.borrow(),
                &key,
                look::field_text(w, names).trim(),
            )
        });
        view.say(w, result.unwrap_or_else(|e| e))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_requires_observations_before_and_after() {
        let mut trace = rows("0 0 100; 10 5 0; 20 5 0; 30 5 0; 40 5 0").unwrap();
        let decide = |t: &[Sample], when| {
            recovery_evidence(t, [0.1, 0.1, 1.], 0.01, when)
                .unwrap()
                .status
        };
        assert_eq!(decide(&trace, None), Status::Inconclusive);
        assert_eq!(decide(&trace, Some(31)), Status::Inconclusive);
        assert_eq!(decide(&trace, Some(25)), Status::Passed);
        trace[4].travel_mm = 6.;
        assert_eq!(decide(&trace, Some(25)), Status::Failed);
    }
    #[test]
    fn stopping_intervals_include_uncertainty_and_every_restart() {
        let mut trace = rows("0 0 100; 200000000 10 0; 300000000 10 0").unwrap();
        let classify =
            |samples: &[Sample], metres| measurement(samples, [0.2, 0.1, 1.], metres).unwrap();
        assert_eq!(classify(&trace, 0.011).status, Status::Passed);
        assert_eq!(classify(&trace, 0.010).status, Status::Inconclusive);
        assert_eq!(classify(&trace, 0.009).status, Status::Failed);
        trace.extend(rows("400000000 11 10; 500000000 12 0; 600000000 12 0").unwrap());
        assert_eq!(classify(&trace, 0.05).restarts, 1);
        assert_eq!(classify(&trace, 0.05).status, Status::Failed);
    }
}

pub(super) fn acceptance(
    s: &Session,
    id: &str,
    controller: &str,
    units: &[String; 2],
    inputs: &mut Inputs,
) -> Result<lince_ailuros_project::acceptance::campaign::safety::Stop, String> {
    studies::name(id)?;
    let path = format!("{ROOT}{id}.json");
    let entry = s
        .sources()
        .get(&path)
        .filter(|f| f.role == Role::Evidence)
        .ok_or_else(|| format!("Missing stop trial {id}."))?;
    let t: Trial = studies::decode(&entry.bytes)?;
    let (now, slots, margin) = active(s, &Key::new(Controller::KIND, controller)?)?;
    if t.label()? != path
        || &t.units != units
        || t.controller != controller
        || t.slots != slots
        || t.inputs != now
    {
        return Err(format!(
            "Stop observation {id} belongs to a different installed pair or controller."
        ));
    }
    t.units_match(s)?;
    let d = recovery_evidence(&t.samples, t.accuracy, margin, t.recovery)?;
    inputs.include(&t.inputs)?;
    inputs.add(s, &path)?;
    Ok(lince_ailuros_project::acceptance::campaign::safety::Stop {
        cause: t.condition,
        kind: t.kind,
        path,
        conclusion: d.summary,
        passed: d.status == Status::Passed && d.restarts == 0,
    })
}
