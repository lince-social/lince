//! Disturb one input to the same closed-loop plant and then restore
//! the normal observations. A recovery probe offers a new request with
//! a current timestamp, without issuing another local enable.
use super::*;
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Scenario {
    controller: String,
    cause: String,
    at: u64,
    recovery: u64,
}
impl Scenario {
    fn reason(&self) -> Result<Reason, String> {
        match self.cause.as_str() {
            "stale" => Ok(Reason::StaleSensor),
            "link" => Ok(Reason::LinkLost),
            "unknown" => Ok(Reason::WrongPod),
            "conflict" => Ok(Reason::Conflict),
            "calibration" => Ok(Reason::StaleCalibration),
            _ => Err("Choose stale, link, unknown, conflict or calibration.".into()),
        }
    }
}
pub(super) struct Injection {
    at: u64,
    recovery: u64,
    reason: Reason,
    mover: RoutePoint,
    period: u64,
}
impl Injection {
    fn prepare(c: &Scenario, p: &Plan, m: &Model) -> Result<Self, String> {
        p.check(&m.c)?;
        let dt = p.timing[0];
        if c.at < 2 * dt
            || c.at % dt != 0
            || c.recovery % dt != 0
            || c.recovery <= c.at
            || c.recovery.saturating_add(2 * dt) > m.c.end()
            || p.missed
                .iter()
                .any(|&ns| ns >= c.at - dt && ns <= c.recovery + 2 * dt)
        {
            return Err("Choose distinct control ticks for fault and recovery. Allow two ticks on each side and avoid missed updates.".into());
        }
        let mover = p
            .route
            .iter()
            .rev()
            .find(|r| r.delivered < c.at)
            .filter(|r| r.until > c.at && (r.forward_mm_s != 0. || r.yaw_rad_s != 0.))
            .ok_or("Inject a fault while a nonzero request is still active.")?
            .clone();
        Ok(Self {
            at: c.at,
            recovery: c.recovery,
            reason: c.reason()?,
            mover,
            period: dt,
        })
    }
    fn proposal(&self, ns: u64) -> RoutePoint {
        RoutePoint {
            delivered: ns,
            issued: ns,
            until: ns + 2 * self.period,
            ..self.mover.clone()
        }
    }
    pub(super) fn apply(
        &self,
        ns: u64,
        pair: &mut VirtualPair,
        obs: &mut Observation,
        request: &mut Option<RoutePoint>,
        prior: &[Tick],
    ) -> Result<(), String> {
        if ns == self.at
            && prior
                .last()
                .is_none_or(|t| t.state != "Following" || t.duty == [0.; 2])
        {
            return Err(
                "The drive was already inactive. Choose an earlier simulation time.".into(),
            );
        }
        if ns == self.recovery {
            *request = Some(self.proposal(ns));
        } else if ns >= self.at && ns < self.recovery {
            match self.reason {
                // A packet from before the preceding encoder sample.
                Reason::StaleSensor => obs.captured_ns = self.at - 2 * self.period,
                Reason::WrongPod => obs.identity ^= 1,
                Reason::LinkLost => {
                    *request = None;
                    pair.trip(ns, self.reason)
                }
                Reason::StaleCalibration => pair.trip(ns, self.reason),
                Reason::Conflict => {
                    let mut rival = self.proposal(ns);
                    rival.requester = if self.mover.requester == "karma" {
                        "workspace"
                    } else {
                        "karma"
                    }
                    .into();
                    *request = Some(rival)
                }
                _ => return Err("Unsupported simulated condition.".into()),
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    summary: String,
    transitions: Vec<String>,
    trace: Vec<Tick>,
    restarts: usize,
    refused: bool,
    tripped: bool,
}
fn run(
    c: &Scenario,
    p: &Plan,
    m: &Model,
    admit: impl Fn(usize, f64) -> Result<(), String>,
) -> Result<Outcome, String> {
    let injection = Injection::prepare(c, p, m)?;
    let (record, _) = exercise(p, m, admit, Some(&injection))?;
    let at = record
        .ticks
        .iter()
        .position(|t| t.ns == c.at)
        .ok_or("The simulation ended before the fault.")?;
    let recovery = record
        .ticks
        .iter()
        .position(|t| t.ns == c.recovery)
        .ok_or("The simulation ended before the recovery probe.")?;
    if record.ticks.len() < recovery + 3 {
        return Err("Too few post-recovery ticks to evaluate a restart.".into());
    }
    let expected = format!("{:?}", injection.reason);
    let fault = &record.ticks[at];
    let tripped = fault.state == "Stopping"
        && fault.reason.as_deref() == Some(expected.as_str())
        && fault.duty == [0.; 2];
    let refused = record.ticks[recovery].refused;
    let active = |t: &Tick| t.state == "Following" || t.duty != [0.; 2];
    let restarts = record.ticks[recovery..]
        .iter()
        .enumerate()
        .filter(|(i, t)| active(t) && (*i == 0 || !active(&record.ticks[recovery + *i - 1])))
        .count();
    let quiet = record.ticks[at..].iter().all(|t| !active(t));
    let status = if !record.complete {
        "Inconclusive after loss of support or voltage"
    } else if tripped && refused && quiet && restarts == 0 {
        "Passed in simulation"
    } else {
        "Failed in simulation"
    };
    let summary = format!(
        "{status} · {} at {} ns · expected {expected} · reported {:?}\nRecovered at {} ns · fresh request refused {refused} · {restarts} automatic restarts through {} ns · zero output throughout {quiet}\n{}",
        c.cause, c.at, fault.reason, c.recovery, record.end_ns, record.summary
    );
    Ok(Outcome {
        summary,
        transitions: record.transitions,
        trace: record.ticks,
        restarts,
        refused,
        tripped,
    })
}
struct Fault;
impl Study<4> for Fault {
    type Config = Scenario;
    type Output = Outcome;
    const KIND: &'static str = "drive_fault";
    const TITLE: &'static str = "Stop scenarios";
    const BUDGET_MS: u64 = 60000;
    fn parse(
        &self,
        _: &Shared,
        [controller, cause, a, b]: [String; 4],
    ) -> Result<Scenario, String> {
        let c = Scenario {
            controller,
            cause,
            at: a.parse().map_err(|_| "Give a fault time in whole ns.")?,
            recovery: b.parse().map_err(|_| "Give a recovery time in whole ns.")?,
        };
        c.reason()?;
        Ok(c)
    }
    fn fields(&self, c: &Scenario) -> [String; 4] {
        [
            c.controller.clone(),
            c.cause.clone(),
            c.at.to_string(),
            c.recovery.to_string(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Scenario) -> Result<Job, String> {
        let route = Key::new(Controller::KIND, &c.controller)?;
        let p = route.read::<Plan>(s)?;
        let mut read = key.inputs(s, [route.path()])?;
        let (m, coils) = model(s, &p, &mut read)?;
        Ok(Box::new(move || {
            let out = run(&c, &p, &m, |i, k| coils[i].admit(k))?;
            key.produce(read, "stop-scenario/1", out, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Scenario,
        f: &Field<Outcome>,
        q: &str,
    ) -> Result<String, String> {
        match q {
            "" | "summary" => Ok(f.data.summary.clone()),
            "transitions" => Ok(f.data.transitions.join("\n")),
            _ => {
                let t = q
                    .parse::<u64>()
                    .map_err(|_| "Inspect summary, transitions or an exact tick in ns.")?;
                f.data
                    .trace
                    .iter()
                    .find(|tick| tick.ns == t)
                    .map(Tick::line)
                    .ok_or("Missing tick.".into())
            }
        }
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        v,
        Fault,
        &[
            "Give each simulation its own name. Inject stale encoder data (stale), link loss (link), a different pod (unknown), competing controllers (conflict) or obsolete calibration (calibration).",
            "Restore normal inputs at recovery and send a fresh request without enabling again. Inspect summary, transitions or a tick in ns. Actual stops require separate restrained and floor traces.",
        ],
        [
            ("Saved controller", "first", 110.),
            ("Fault", "stale", 110.),
            ("Inject ns", "40000000", 130.),
            ("Recover ns", "70000000", 130.),
        ],
        "summary",
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fault_matrix_rejects_fresh_motion_after_recovery() {
        let (plan, m) = super::super::tests::fixture();
        for (cause, expected) in [
            ("stale", "StaleSensor"),
            ("link", "LinkLost"),
            ("unknown", "WrongPod"),
            ("conflict", "Conflict"),
            ("calibration", "StaleCalibration"),
        ] {
            let c = Scenario {
                controller: "first".into(),
                cause: cause.into(),
                at: 40_000_000,
                recovery: 70_000_000,
            };
            let out = run(&c, &plan, &m, |_, _| Ok(())).unwrap();
            assert_eq!(out.trace[4].reason.as_deref(), Some(expected));
            assert_eq!(out.trace[4].state, "Stopping");
            assert!(out.tripped && out.refused);
            assert_eq!(out.restarts, 0);
            assert!(out.trace[4..].iter().all(|t| t.duty == [0.; 2]));
        }
    }
}

pub(super) fn acceptance(
    s: &Session,
    id: &str,
    controller: &str,
    inputs: &mut Inputs,
) -> Result<(String, String), String> {
    let k = Key::new(Fault::KIND, id)?;
    let c = k.read::<Scenario>(s)?;
    let field = k.result::<Outcome>(s)?;
    let f = field.data;
    let reason = format!("{:?}", c.reason()?);
    let trace = &f.trace;
    let start = trace
        .iter()
        .position(|t| t.ns == c.at)
        .ok_or("No simulated fault tick.")?;
    let back = trace
        .iter()
        .position(|t| t.ns == c.recovery)
        .ok_or("Missing recovery tick.")?;
    if c.controller != controller
        || field.producer != "stop-scenario/1"
        || !f.tripped
        || !f.refused
        || f.restarts != 0
        || start == 0
        || start >= back
        || back + 2 >= trace.len()
        || !trace[back].refused
        || trace.windows(2).any(|p| p[0].ns >= p[1].ns)
        || trace[start].state != "Stopping"
        || trace[start].reason.as_deref() != Some(reason.as_str())
        || !trace[..start]
            .iter()
            .any(|t| t.state == "Following" && t.duty != [0.; 2])
        || trace[start..]
            .iter()
            .any(|t| t.state == "Following" || t.duty != [0.; 2])
    {
        return Err(format!(
            "Review simulated fault {id}. Require active motion followed by zero drive and no restart."
        ));
    }
    let route = Key::new(Controller::KIND, controller)?;
    let mut expected = k.inputs(s, [route.path()])?;
    let p = route.read::<Plan>(s)?;
    let (m, _) = model(s, &p, &mut expected)?;
    Injection::prepare(&c, &p, &m)?;
    if expected != field.inputs
        || trace
            .last()
            .is_none_or(|tick| tick.ns < m.c.end().saturating_sub(p.timing[0]))
    {
        return Err(format!(
            "Review the input set and duration of simulated fault {id}."
        ));
    }
    inputs.include(&expected)?;
    inputs.add(s, &k.output())?;
    Ok((c.cause, k.output()))
}
