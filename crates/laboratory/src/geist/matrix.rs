//! Measurement index for retained worker captures. A successful scalar comparison applies
//! only to that trial. It cannot attest a native interaction, a target scene or a device.
//! Digests refer to canonical JSON. Keep the original capture to reproduce a failing case.
use super::fingerprint;

use serde::{Deserialize, Serialize};

use super::{
    Digest, encode, engineering, goals, learning, runtime, scenarios, site, wind,
    worker::{self, Capture, Evidence, Subject},
};

const RUNS: usize = 64;
const LIMIT: usize = 2 << 20;
const CHECKS: usize = 96;
// v1 labelled the Pareto frontier count as all feasible layouts. Regenerate
// that exact history on reopen while reporting both populations in v2.
const SCHEMA: u16 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Pass,
    Fail,
    Unmeasured,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Relation {
    Equal,
    AtLeast,
    AtMost,
    Below,
    Above,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    pub stage: u8,
    pub reference: String,
    pub unit: String,
    pub relation: Relation,
    pub expected: f64,
    pub absolute_tolerance: f64,
    pub observed: Option<f64>,
    pub verdict: Verdict,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub stage: u8,
    pub proposed: String,
    pub implemented_unit: String,
    pub frame_or_scope: String,
    pub reference: String,
    pub passing_measurements: usize,
    pub failing_measurements: usize,
    /// One explicit open requirement plus any unavailable measurements.
    pub unmeasured: usize,
    pub native: Verdict,
    pub target_scene: Verdict,
    pub physical: Verdict,
    pub open: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub fixture: String,
    pub mode: String,
    pub operation: String,
    pub ticket: goals::Ticket,
    pub source: Digest,
    pub input_digest: Digest,
    pub observations: Digest,
    pub evaluator: Digest,
    pub suite: Digest,
    pub authority: Vec<goals::Capability>,
    pub roles: std::collections::BTreeMap<String, Digest>,
    pub enforcement: String,
    pub seed: u64,
    pub steps: u64,
    pub elapsed_ms: u64,
    pub trace_bytes: u64,
    pub trace_digest: Digest,
    pub reported_feasible: bool,
    /// Equal evidence on a previous invocation of the same task. This is not a cold replay.
    pub repeated_trace: Option<bool>,
    pub measurements: Vec<Measurement>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Matrix {
    pub schema: u16,
    pub implementation_revision: String,
    pub recovery: String,
    pub coverage: Vec<Coverage>,
    pub engineering: Vec<engineering::Capability>,
    pub trials: Vec<Trial>,
}

// These describe the verification boundary. Obtain grants, unavailable engineering
// actions and operation versions from their actual owners when preparing the index.
const STAGES: [(&str, &str, &str, &str, &str); 16] = [
    (
        "Control",
        "impulse or light edge",
        "gravity and driver time",
        "unbound visit",
        "Exercise native grant, veto and manual release",
    ),
    (
        "Time",
        "committed tick",
        "master nanoseconds",
        "uninterrupted trace",
        "Compare rates, seek and cold restore across processes",
    ),
    (
        "Area",
        "member crossing",
        "area membership and world metres",
        "ordered visits",
        "Repeat for a user drawn boundary and nested grants",
    ),
    (
        "Redesign",
        "gust response or clock period",
        "gravity and moving frame",
        "passive and displaced forcing",
        "Reopen saved clock and verify on target mechanism",
    ),
    (
        "Engineering",
        "owner operation",
        "joint, sketch and net",
        "pose inverse and material law",
        "Exercise each owner and unavailable adapter in native editors",
    ),
    (
        "Experiment",
        "task and budget",
        "source and role digests",
        "sealed experiment contract",
        "Compare Fiote and direct edits to the same task",
    ),
    (
        "Training",
        "action or epoch",
        "hinge radians and seconds",
        "reference and refined step",
        "Repeat across seeds and interrupted optimizers",
    ),
    (
        "Karma",
        "rule",
        "gust and body",
        "nominal, reversed and shifted gust",
        "Inspect a user edit and deploy the edited rule",
    ),
    (
        "Deployment",
        "artifact and vector",
        "declared runtime schema",
        "golden vectors and owner replay",
        "Cold load on deployment target and revoke authority",
    ),
    (
        "Prediction",
        "forecast or bell strike",
        "eight horizons or bell contact",
        "persistence and independent owner",
        "Test out of distribution and abstention",
    ),
    (
        "Context",
        "bounded regional page",
        "Desk revision and region",
        "host query",
        "Capture host authority, privacy, latency and scale separately",
    ),
    (
        "Reconstruction",
        "calibrated sample",
        "registered local metres",
        "survey control points",
        "Compare target capture with independent survey",
    ),
    (
        "Materials",
        "lot and posting",
        "private branch grams",
        "mass audit and provenance",
        "Test concurrent native edits and recovery",
    ),
    (
        "Homestead",
        "layout and member",
        "registered site and millimetres",
        "given brief and stock",
        "Reopen saved hillside and verify changed constraints",
    ),
    (
        "Scenarios",
        "branch and disturbance",
        "local owner units",
        "passive and withdrawal controls",
        "Reopen saved bridge and exercise native perturbations",
    ),
    (
        "Integration",
        "occupied room",
        "private furnished site",
        "construction, visit and load",
        "Record native journeys, retained artifacts, hardware and physical fidelity",
    ),
];

impl Matrix {
    pub fn new(revision: &str) -> Self {
        let coverage = STAGES
            .iter()
            .enumerate()
            .map(|(index, &(name, unit, frame, reference, open))| Coverage {
                stage: (index + 1) as u8,
                proposed: name.into(),
                implemented_unit: unit.into(),
                frame_or_scope: frame.into(),
                reference: reference.into(),
                passing_measurements: 0,
                failing_measurements: 0,
                unmeasured: 1,
                native: Verdict::Unmeasured,
                target_scene: Verdict::Unmeasured,
                physical: Verdict::Unmeasured,
                open: open.into(),
            })
            .collect();
        Self {
            schema: SCHEMA,
            implementation_revision: match revision.trim() {
                "" => "unknown".into(),
                value if value.len() <= 128 => value.into(),
                _ => "unknown".into(),
            },
            recovery: "Private trial. Retain the sealed input and report with Keep. Reopen by digest or discard the branch. Adoption and undo need separate host receipts.".into(),
            coverage,
            engineering: engineering::coverage(),
            trials: Vec::new(),
        }
    }

    pub fn record(&mut self, capture: &Capture) -> Result<(), String> {
        if self.trials.len() >= RUNS || capture.enforcement.len() > 256 {
            return Err("Measurement index full or worker label too long".into());
        }
        let input = &capture.input;
        let report = &capture.report;
        let (input_digest, _) = fingerprint(input, 16 << 20)?;
        let task = input.subject.resolve(input.draft.clone())?;
        let offer = task.offer();
        if input.ticket != report.ticket
            || input.ticket.task != task.id()?
            || report.source != offer.base
            || !(1..=input.draft.budget.trials).contains(&input.ticket.trial)
        {
            return Err("Trial, source or task does not match the retained experiment".into());
        }
        let (trace_digest, trace_bytes) = fingerprint(&report.evidence, 32 << 20)?;
        let repeated_trace = self
            .trials
            .iter()
            .rev()
            .find(|r| r.ticket.task == input.ticket.task)
            .map(|r| r.trace_digest == trace_digest);
        let mut rows = Rows::default();
        rows.flag(
            6,
            "step budget respected",
            report.steps <= input.draft.budget.steps,
        );
        rows.flag(
            6,
            "wall budget respected",
            capture.elapsed_ms <= input.draft.budget.wall_ms,
        );
        rows.flag(
            6,
            "stock within reserved mass",
            report.material_g <= input.draft.budget.material_g,
        );
        let fixture = rows.inspect(&input.subject, &report.evidence, self.schema)?;
        if let Evidence::Room(c) = &report.evidence
            && !input.draft.targets.is_empty()
        {
            if c.targets.len() != input.draft.targets.len() {
                return Err("missing angle measurements".into());
            }
            let mut worst = Some(f64::NEG_INFINITY);
            for (check, target) in c.targets.iter().zip(&input.draft.targets) {
                worst = worst
                    .zip(check.worst)
                    .map(|(prior, value)| prior.max(value - target.tolerance));
            }
            rows.measure(
                6,
                "largest angle error minus tolerance",
                "rad",
                AtMost,
                0.,
                worst,
            );
        }
        let trial = Trial {
            fixture,
            mode: "worker simulation, interaction path unobserved".into(),
            operation: worker::NAME.into(),
            ticket: report.ticket,
            source: report.source,
            input_digest,
            observations: offer.observations,
            evaluator: offer.evaluator,
            suite: offer.suite,
            authority: offer
                .actions
                .iter()
                .filter(|op| task.allowed(op, offer))
                .cloned()
                .collect(),
            roles: offer.roles.clone(),
            enforcement: capture.enforcement.clone(),
            seed: input.draft.seed,
            steps: report.steps,
            elapsed_ms: capture.elapsed_ms,
            trace_bytes,
            trace_digest,
            reported_feasible: report.feasible,
            repeated_trace,
            measurements: rows.0,
        };
        // Check capacity and schema before changing any counters. No raw traces or
        // private regional pages are retained in the index.
        if trial.measurements.len() > CHECKS
            || self.bytes()?.len() + encode(&trial)?.len() + 512 > LIMIT
        {
            return Err("Retain this index and start a new one".into());
        }
        for row in &trial.measurements {
            let stage = &mut self.coverage[usize::from(row.stage) - 1];
            match row.verdict {
                Verdict::Pass => stage.passing_measurements += 1,
                Verdict::Fail => stage.failing_measurements += 1,
                Verdict::Unmeasured => stage.unmeasured += 1,
            }
        }
        self.trials.push(trial);
        Ok(())
    }

    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        if !(1..=SCHEMA).contains(&self.schema)
            || self.trials.len() > RUNS
            || self.coverage.len() != STAGES.len()
            || self.trials.iter().any(|t| t.measurements.len() > CHECKS)
            || self.coverage.iter().enumerate().any(|(i, s)| {
                s.stage as usize != i + 1
                    || [s.passing_measurements, s.failing_measurements, s.unmeasured]
                        .into_iter()
                        .any(|n| n > RUNS * CHECKS + 1)
            })
        {
            return Err("Invalid measurement index".into());
        }
        let bytes = encode(self)?;
        if bytes.len() > LIMIT {
            return Err("Measurement index exceeds limit".into());
        }
        Ok(bytes)
    }

    /// Bind the final row to the retained capture even if a valid matrix was
    /// accidentally copied from a sibling branch. Earlier entries remain summaries.
    pub fn validate_latest(&self, capture: &Capture) -> Result<(), String> {
        let last = self.trials.last().ok_or("Missing trial measurement")?;
        let mut generated = Self::new(&self.implementation_revision);
        generated.schema = self.schema;
        generated.record(capture)?;
        let mut observed = generated.trials.pop().ok_or("Empty measurement")?;
        // The independent record has no history. Reopen validates this link.
        observed.repeated_trace = last.repeated_trace;
        if encode(&observed)? != encode(last)? {
            return Err("Measurement belongs to another capture".into());
        }
        Ok(())
    }

    pub fn summary(&self) -> String {
        let mut pass = 0;
        let mut fail = 0;
        let mut gap = self.coverage.len();
        for row in self.trials.iter().flat_map(|r| &r.measurements) {
            match row.verdict {
                Verdict::Pass => pass += 1,
                Verdict::Fail => fail += 1,
                Verdict::Unmeasured => gap += 1,
            }
        }
        let stages = self
            .coverage
            .iter()
            .filter(|s| s.passing_measurements != 0 || s.failing_measurements != 0)
            .count();
        format!(
            "{} trials · {stages}/16 stages sampled · {pass} passed · {fail} failed · {gap} open · native, target and physical checks open",
            self.trials.len()
        )
    }
}

#[derive(Default)]
struct Rows(Vec<Measurement>);

use Relation::{Above, AtLeast, AtMost, Below, Equal};

impl Rows {
    fn measure(
        &mut self,
        stage: u8,
        reference: &str,
        unit: &str,
        relation: Relation,
        expected: f64,
        observed: impl Into<Option<f64>>,
    ) {
        let observed = observed.into().filter(|x| x.is_finite());
        let verdict = relation.compare(expected, observed);
        self.0.push(Measurement {
            stage,
            reference: reference.into(),
            unit: unit.into(),
            relation,
            expected,
            absolute_tolerance: 0.,
            observed,
            verdict,
        });
    }

    fn flag(&mut self, stage: u8, reference: &str, value: bool) {
        self.measure(
            stage,
            reference,
            "boolean",
            Equal,
            1.,
            f64::from(u8::from(value)),
        );
    }
}

impl Relation {
    fn compare(self, expected: f64, observed: Option<f64>) -> Verdict {
        match observed {
            None => Verdict::Unmeasured,
            Some(x) => {
                let meets = match self {
                    Equal => x == expected,
                    AtLeast => x >= expected,
                    AtMost => x <= expected,
                    Below => x < expected,
                    Above => x > expected,
                };
                if meets { Verdict::Pass } else { Verdict::Fail }
            }
        }
    }
}

impl Rows {
    fn inspect(&mut self, subject: &Subject, evidence: &Evidence, schema: u16) -> Result<String, String> {
        use scenarios::bridge::Outcome;
        let name = match (subject, evidence) {
            (Subject::Room { will, plan }, Evidence::Room(c)) => {
                if c.actual.visit.will != *will || c.actual.visit.plan != *plan {
                    return Err("Visit belongs to a different plan".into());
                }
                self.visit(c, schema);
                return Ok(format!("Room {will:?}"));
            }
            (Subject::Area, Evidence::Area(a)) => {
                self.measure(3, "room entries", "count", Equal, 3., a.room_entries as f64);
                self.measure(
                    3,
                    "member visits",
                    "count",
                    Equal,
                    2.,
                    a.member_visits as f64,
                );
                self.flag(3, "stale reply refused", a.delayed_reply_refused);
                self.flag(3, "storage order independent", a.order_independent);
                self.measure(3, "hover error", "m", Below, 0.001, a.hover_error_m.abs());
                if let Some(field)=&a.field {
                    self.measure(3,"opposing fields","N",Equal,1.,a.force_n[1]);
                    self.measure(3,"uncapped sum","N",Equal,3.,field.saturation_before_n[1]);
                    self.measure(3,"bounded sum","N",Equal,2.,field.saturation_after_n[1]);
                    self.measure(3,"moving sensor error","N",AtMost,1e-12,
                        (field.sensor_n[2][1]-3.2).abs());
                    self.measure(3,"buoyancy change error","N",AtMost,1e-12,
                        (a.buoyancy_n[1]-a.buoyancy_n[0]-1.962).abs());
                    self.measure(3,"fluid reaction imbalance","N",Equal,0.,
                        field.drag_n+a.drag_reaction_n);
                    self.measure(3,"open-system impulse","N s",Equal,-0.04,field.injected_ns);
                    self.measure(3,"transferred mass","kg",Equal,1.,a.transferred_kg);
                    self.measure(3,"mass imbalance","kg",AtMost,1e-12,
                        (field.reservoir_change_kg+a.transferred_kg).abs());
                }
                "Area"
            }
            (Subject::Engineering | Subject::Assembly(_), Evidence::Engineering(e)) => {
                if let Some(fit)=&e.fit {
                    self.flag(5,"selected fastener repaired independently",
                        fit.occurrence==e.bolts[0].occurrence && fit.face==e.bolts[0].face
                        && e.bolts[1].occurrence!=fit.occurrence && e.bolts[1].length_mm==40.);
                    self.measure(5,"folding clearance","mm",AtLeast,0.,fit.folding_clearance_mm);
                    self.measure(5,"washer stack spare length","mm",AtLeast,0.,fit.spare_length_mm);
                    self.measure(5,"assumed friction margin","N",AtLeast,0.,fit.slip_margin_n);
                    self.flag(5,"bore and countersink clear under load",fit.holds_under_assumptions);
                }
                if let Some(point)=&e.operating_point {
                    self.flag(5,"die process and both references",point.verified());
                    if matches!(subject,Subject::Engineering) {
                        self.measure(5,"310 K series resistance error","ohm",AtMost,1e-6,
                            (point.response.series_ohm-509.5).abs());
                        self.measure(5,"plate and via capacitance error","F",AtMost,1e-23,
                            (point.response.shunt_f-52e-18).abs());
                        self.measure(5,"DC divider voltage error","V",AtMost,1e-10,
                            (point.response.dc_out_v-10_000./10_559.5).abs());
                    }
                }
                // Older captures predate the moving insertion. Retain their
                // original rows when validating their stored measurements.
                if let Some(transfer) = e.pin_transfer {
                    self.measure(
                        4,
                        "moving link insertion time",
                        "ns",
                        Equal,
                        20_000_000.,
                        transfer.at_ns as f64,
                    );
                    self.measure(
                        4,
                        "carried bob displacement",
                        "m",
                        AtMost,
                        1e-12,
                        transfer.endpoint_error_m,
                    );
                    self.measure(
                        4,
                        "carried bob speed error",
                        "rad/s",
                        AtMost,
                        1e-12 * transfer.original.rate.abs().max(1.),
                        transfer.speed_error_rad_s,
                    );
                    let [light, heavy] = e.shoulder_load;
                    // Independent horizontal rail references at 100 ms,
                    // including saturation at 0.5 N m on the heavier load.
                    self.measure(
                        5,
                        "one kilogram shoulder angle error",
                        "rad",
                        Below,
                        1e-9,
                        light.observed.map(|m| (m.angle - 0.025).abs()),
                    );
                    self.measure(
                        5,
                        "four kilogram shoulder angle error",
                        "rad",
                        Below,
                        1e-9,
                        heavy.observed.map(|m| (m.angle - 0.015625).abs()),
                    );
                    self.flag(
                        5,
                        "loaded motion distinguished from reach",
                        light.feasible && !heavy.feasible,
                    );
                }
                self.measure(
                    5,
                    "shoulder residual",
                    "solver residual",
                    Below,
                    1e-7,
                    e.shoulder_residual.abs(),
                );
                self.measure(
                    5,
                    "return displacement",
                    "m",
                    AtMost,
                    1e-9,
                    e.return_error_m.abs(),
                );
                self.measure(
                    5,
                    "copper resistance increase",
                    "ohm",
                    Above,
                    0.,
                    e.copper_delta_ohm,
                );
                self.measure(
                    5,
                    "independent jaw residual",
                    "solver residual",
                    AtMost,
                    1e-8,
                    e.jaw_residual.abs(),
                );
                self.measure(
                    5,
                    "die terminal current imbalance",
                    "A",
                    AtMost,
                    1e-9,
                    e.extraction.balance_error_a,
                );
                if matches!(subject, Subject::Engineering) {
                    self.measure(
                        5,
                        "five-square die reference",
                        "ohm",
                        Equal,
                        504.,
                        e.strip_ohm,
                    );
                }
                "Assembly"
            }
            (Subject::Wind | Subject::WindTrial(_), Evidence::Wind(c)) => {
                self.measure(
                    4,
                    "feasible frontier",
                    "designs",
                    AtLeast,
                    1.,
                    c.frontier.len() as f64,
                );
                let cases = c
                    .frontier
                    .first()
                    .and_then(|&i| c.candidates.get(i))
                    .map(|d| &d.results);
                self.measure(
                    4,
                    "gust cases on first frontier design",
                    "count",
                    Equal,
                    3.,
                    cases.map(|r| r.len() as f64),
                );
                self.measure(
                    4,
                    "peak deflection including uncertainty",
                    "rad",
                    Below,
                    3_f64.to_radians(),
                    cases.and_then(|r| {
                        r.iter()
                            .map(|m| m.angle_rad.abs() + m.angle_bound)
                            .reduce(f64::max)
                    }),
                );
                self.measure(
                    4,
                    "peak rate including uncertainty",
                    "rad/s",
                    Below,
                    0.12,
                    cases.and_then(|r| {
                        r.iter()
                            .map(|m| m.rate_rad_s.abs() + m.rate_bound)
                            .reduce(f64::max)
                    }),
                );
                self.measure(
                    4,
                    "free response cases",
                    "count",
                    Equal,
                    3.,
                    cases.map(|r| r.iter().filter(|m| m.free).count() as f64),
                );
                "Wind"
            }
            (Subject::Clock, Evidence::Clock(c)) => {
                self.clock(c);
                "Clock"
            }
            (Subject::Lesson(lesson), Evidence::Learning(r)) => {
                self.flag(7, "recorded hand demonstration", lesson.validate().is_ok());
                self.flag(
                    7,
                    "independent deployment artifact",
                    r.artifact.as_ref().is_some_and(|v| !v.is_empty()),
                );
                self.flag(7, "unassisted control", r.feasible);
                "Hand demonstration"
            }
            (Subject::Rule { .. }, Evidence::Learning(r)) => {
                self.learn(&learning::Study::Wind, r);
                "Edited Karma rule"
            }
            (Subject::Learn(study) | Subject::Epoch(study), Evidence::Learning(r)) => {
                self.learn(study, r)
            }
            (Subject::Site(s), Evidence::Site(r)) => {
                self.hillside(s, r, schema)?;
                return Ok(format!("Hillside {:?}", s.mode));
            }
            (Subject::Household(s), Evidence::Household(h)) => {
                self.hillside(s, &h.site, schema)?;
                self.visit(&h.visit, schema);
                self.clock(&h.clock);
                self.chair(&h.chair);
                self.flag(
                    16,
                    "occupied plan on frontier",
                    h.site.frontier.contains(&h.index) && h.index < h.site.alternatives.len(),
                );
                self.flag(
                    16,
                    "furnished stock reconciled",
                    h.ledger.audit().is_ok() && h.ledger.pending().next().is_none(),
                );
                self.measure(
                    16,
                    "furnishing lots",
                    "lots",
                    Equal,
                    9.,
                    h.inventory
                        .iter()
                        .filter(|f| h.ledger.lot(f.lot).is_some())
                        .count() as f64,
                );
                self.flag(
                    16,
                    "occupied welcome restored",
                    h.visit.checkpoint_equal && h.visit.replay_equal,
                );
                return Ok(format!("Occupied hillside {:?}", s.mode));
            }
            (Subject::Chair, Evidence::Chair(c)) => {
                self.chair(c);
                "Chair"
            }
            (Subject::Bridge, Evidence::Bridge(b)) => {
                self.measure(
                    15,
                    "central and neighbour centered, offset and released",
                    "passive crossings",
                    Equal,
                    6.,
                    b.trials
                        .iter()
                        .take(2)
                        .flat_map(|t| [&t.centered, &t.offset, &t.released])
                        .filter(|x| x.outcome == Outcome::Passive)
                        .count() as f64,
                );
                self.flag(
                    15,
                    "assistance withdrawn",
                    b.assisted.outcome == Outcome::Assisted
                        && b.withdrawn.outcome == Outcome::Incomplete,
                );
                self.flag(
                    15,
                    "missing span impassable",
                    b.missing.outcome == Outcome::Incomplete,
                );
                self.measure(
                    15,
                    "missing span wheel drops",
                    "count",
                    AtLeast,
                    1.,
                    b.missing.wheel_drops as f64,
                );
                let release = b.trials.first().map(|t| &t.released);
                self.measure(
                    15,
                    "released discharge ratio",
                    "fraction",
                    AtLeast,
                    0.99,
                    release.map(|x| x.discharge_m3_s / x.baseline_m3_s),
                );
                self.measure(
                    15,
                    "released bearing",
                    "m",
                    AtLeast,
                    0.15,
                    release.map(|x| x.min_bearing_m),
                );
                "Stone bridge"
            }
            (Subject::Tank, Evidence::Tank(tanks)) => {
                self.measure(
                    15,
                    "water comparisons",
                    "count",
                    Equal,
                    6.,
                    tanks.len() as f64,
                );
                let cases = [
                    ("rain, wait", 7., 0.),
                    ("rain, pump", 9., 1.),
                    ("rain, reconsider", 7., 0.),
                    ("dry, wait", 4., 0.),
                    ("dry, pump", 6., 1.),
                    ("dry, reconsider", 6., 1.),
                ];
                for (i, (case, litres, cost)) in cases.into_iter().enumerate() {
                    self.measure(
                        15,
                        &format!("{case} at 90 s"),
                        "L",
                        Equal,
                        litres,
                        tanks.get(i).map(|t| t.at_90_l as f64),
                    );
                    self.measure(
                        15,
                        case,
                        "pump starts",
                        Equal,
                        cost,
                        tanks.get(i).map(|t| t.cost as f64),
                    );
                }
                "Tank"
            }
            _ => return Err("Worker evidence does not belong to this subject".into()),
        };
        Ok(name.into())
    }

    fn visit(&mut self, c: &scenarios::Comparison, schema: u16) {
        use runtime::Will;
        let visit = &c.actual.visit;
        self.measure(
            1,
            "rejected actions applied",
            "count",
            Equal,
            0.,
            visit
                .log
                .iter()
                .filter(|r| !r.accepted && r.applied.is_some())
                .count() as f64,
        );
        self.measure(
            1,
            "ordinary impulses",
            "count",
            Equal,
            0.,
            c.ordinary.visit.impulses as f64,
        );
        self.flag(15, "measured room response", c.actual.goal_met());
        self.flag(2, "checkpoint restores exact trial", c.checkpoint_equal);
        self.flag(2, "replay reproduces trajectory", c.replay_equal);
        if visit.plan != runtime::VisitPlan::for_will(visit.will) {
            return;
        }
        match visit.will {
            Will::Welcome => {
                self.measure(
                    1,
                    "one welcome impulse",
                    "count",
                    Equal,
                    1.,
                    visit.impulses as f64,
                );
                let impulse = visit.log.iter().find_map(|r| match r.applied {
                    Some(runtime::Command::Impulse(x)) => Some(x),
                    _ => None,
                });
                self.measure(1, "signed welcome impulse", "N m s", Equal, 0.2, impulse);
                if schema >= 2 {
                    let at = |t| visit.samples.iter().find(|s| s.at_ns == t);
                    self.measure(
                        2, "welcome rate error at delivery", "rad/s", AtMost, 1e-12,
                        at(2_700_000_000).map(|s| (s.left.rate - 0.20).abs()),
                    );
                    self.measure(
                        2, "welcome impulse energy error", "J", AtMost, 1e-12,
                        (visit.energy_j - 0.020).abs(),
                    );
                    self.flag(2, "masked firmware rise at three seconds",
                        at(3_000_000_000).is_some_and(|s| s.firmware && !s.delivered)
                            && !visit.driver_rises_ns.contains(&3_000_000_000));
                    self.flag(2, "normal pulse after handover",
                        at(4_000_000_000).is_some_and(|s| s.firmware && s.delivered && s.current_a > 0.)
                            && visit.driver_rises_ns.contains(&4_000_000_000));
                    self.flag(2, "passive hinge remains at rest",
                        !c.ordinary.visit.samples.is_empty()
                            && c.ordinary.visit.samples.iter().all(|s| s.left == runtime::Motion::default()));
                }
                let expected = (0_u64..8).map(|n| (2_700_000_000 + n * 100_000_000, n % 2 == 0));
                self.flag(
                    15,
                    "four flash pairs at 100 ms intervals",
                    visit.override_edges.iter().copied().eq(expected),
                );
            }
            Will::Ordinary => self.measure(
                15,
                "ordinary override edges",
                "count",
                Equal,
                0.,
                visit.override_edges.len() as f64,
            ),
            Will::Careful | Will::Communicating => {
                self.measure(
                    15,
                    "paired cycles",
                    "cycles",
                    AtLeast,
                    3.,
                    c.actual.matched_cycles as f64,
                );
                self.flag(15, "synchronized motion", c.actual.synchronous);
            }
            Will::Shy | Will::Playful => self.measure(
                15,
                "responsive push",
                "count",
                AtLeast,
                1.,
                visit.impulses as f64,
            ),
        }
    }

    fn clock(&mut self, c: &wind::Clock) {
        self.measure(
            4,
            "frame speed including uncertainty",
            "rad/s",
            Below,
            0.12,
            c.frame_peak_rate + c.frame_rate_bound,
        );
        self.measure(
            4,
            "complete clock periods",
            "count",
            AtLeast,
            9.,
            c.periods.len() as f64,
        );
        self.measure(
            4,
            "maximum period error",
            "fraction",
            AtMost,
            0.01,
            c.periods
                .iter()
                .map(|p| (p / c.period_s - 1.).abs())
                .reduce(f64::max),
        );
        self.measure(
            4,
            "accumulated drift",
            "periods",
            Below,
            0.05,
            c.drift_s.abs() / c.period_s,
        );
        self.measure(
            4,
            "frame peak",
            "rad",
            Below,
            3_f64.to_radians(),
            c.frame_peak_rad.abs() + c.frame_angle_bound,
        );
        self.measure(
            4,
            "alternating amplitude error",
            "fraction",
            AtMost,
            0.05,
            c.peaks
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let sign = if i % 2 == 0 { 1. } else { -1. };
                    (sign * p / c.amplitude_rad - 1.).abs()
                })
                .reduce(f64::max),
        );
    }

    fn chair(&mut self, c: &scenarios::chair::Comparison) {
        // The last branch is the hardware chosen without the withheld loads.
        let branch = c.branches.last();
        self.measure(
            15,
            "nominal chair loads",
            "passes",
            Equal,
            8.,
            branch.map(|b| b.passes as f64),
        );
        self.measure(
            15,
            "chair without assistance",
            "passes",
            Equal,
            8.,
            branch.map(|b| b.passes_after_withdrawal as f64),
        );
        self.measure(
            15,
            "same chair held out",
            "passes",
            Equal,
            8.,
            branch.map(|b| b.held_out_passes as f64),
        );
    }

    fn hillside(&mut self, s: &site::Study, r: &site::Report, schema: u16) -> Result<(), String> {
        if fingerprint(s, 16 << 20)?.0 != r.source {
            return Err("Hillside source does not match".into());
        }
        let context = &r.context;
        self.flag(
            11,
            "bounded survey and nearby reads",
            context.cells <= 256
                && context.nearby_cells <= 256
                && context.candidates <= 4096
                && context.nearby_candidates <= 4096,
        );
        self.flag(
            11,
            "single measured projection",
            context.byte_tokens == context.page_bytes
                && context.slices == 1
                && context.omitted == 0,
        );
        self.flag(
            11,
            "context pinned to the survey",
            context.task == r.source && context.current,
        );
        self.flag(11, "bounded projection complete", context.complete);
        self.measure(
            11,
            "visible surveyed trees",
            "trees",
            Equal,
            s.trees.iter().filter(|t| t.present).count() as f64,
            context.visible_trees as f64,
        );
        self.measure(
            11,
            "largest context page",
            "bytes",
            AtMost,
            32768.,
            context.page_bytes as f64,
        );
        self.measure(
            11,
            "reused identical query",
            "hits",
            AtLeast,
            1.,
            context.cache_hits as f64,
        );
        self.measure(
            12,
            "worst registration error against brief",
            "m",
            AtMost,
            s.brief.max_position_error_m,
            r.accuracy.worst_m,
        );
        self.measure(
            14,
            "feasible layouts",
            "count",
            AtLeast,
            1.,
            (if schema == 1 { r.frontier.len() } else { r.alternatives.len() }) as f64,
        );
        if schema >= 2 {
            self.measure(14, "nondominated layouts", "count", AtLeast, 1., r.frontier.len() as f64);
        }
        self.flag(
            14,
            "frontier indexes retained alternatives",
            !r.frontier.is_empty() && r.frontier.iter().all(|&i| i < r.alternatives.len()),
        );
        let plan = r.alternatives.first();
        let beam = plan.and_then(|p| p.members.first());
        self.measure(
            13,
            "ledger audit",
            "boolean",
            Equal,
            1.,
            plan.map(|p| f64::from(u8::from(p.ledger.audit().is_ok()))),
        );
        self.measure(
            13,
            "uncommitted reservations",
            "lots",
            Equal,
            0.,
            plan.map(|p| p.ledger.pending().count() as f64),
        );
        self.measure(
            13,
            "ridge traced to tree",
            "boolean",
            Equal,
            1.,
            plan.zip(beam)
                .map(|(p, b)| f64::from(u8::from(p.ledger.origins(b.lot).contains(&b.tree)))),
        );
        self.measure(
            14,
            "finished ridge",
            "mm",
            Equal,
            s.brief.ridge_mm as f64,
            beam.map(|b| b.length_mm as f64),
        );
        // Absolute fixture numbers apply only to the unedited synthetic input.
        static SYNTHETIC: std::sync::OnceLock<Digest> = std::sync::OnceLock::new();
        let synthetic = SYNTHETIC.get_or_init(|| {
            fingerprint(&site::Study::default(), 16 << 20)
                .expect("finite synthetic survey")
                .0
        });
        if *synthetic == r.source {
            if schema >= 2 {
                use site::stock::Component::DryWood;
                let layouts: std::collections::BTreeSet<_> = r.alternatives.iter()
                    .map(|p| (p.layout.site, p.layout.rotated, p.layout.stepped)).collect();
                self.measure(14, "distinct feasible synthetic layouts", "count", AtLeast, 2.,
                    layouts.len() as f64);
                let cut = plan.zip(beam).and_then(|(p, b)| p.ledger.postings().iter()
                    .map(|r| &r.change)
                    .find(|c| c.outputs.len() > 1 && c.outputs.iter().any(|o| o.lot.id == b.lot)));
                self.measure(13, "squared stock at crosscut", "g", Equal, 22_500.,
                    cut.map(|c| c.inputs.iter().filter(|p| p.component == DryWood)
                        .map(|p| p.grams as f64).sum::<f64>()));
                self.measure(13, "installed ridge mass", "g", Equal, 21_000.,
                    plan.zip(beam).and_then(|(p, b)| p.ledger.lot(b.lot))
                        .and_then(|l| l.grams.get(&DryWood)).map(|&v| v as f64));
                for (product, label, expected) in [
                    ("Trim", "ridge trim mass", 500.),
                    ("Saw residue", "ridge saw residue mass", 40.),
                    ("Offcut", "ridge offcut mass", 960.),
                ] {
                    let observed = cut.and_then(|c| c.outputs.iter().find(|o| o.lot.name == product))
                        .and_then(|o| o.lot.grams.get(&DryWood)).map(|&v| v as f64);
                    self.measure(13, label, "g", Equal, expected, observed);
                }
                self.measure(13, "compacted fill mass", "g", Equal, 14_400_000.,
                    plan.map(|p| p.earth.fill_g as f64));
                self.measure(13, "loose pile mass", "g", Equal, 4_800_000.,
                    plan.map(|p| p.earth.pile_g as f64));
            }
            let survey = site::score_grove(s)?;
            for (name, expected, measured) in [
                ("matched bases", 12., survey.matched),
                ("missed bases", 0., survey.misses),
                ("duplicate trees", 0., survey.duplicates),
                ("identity switches", 0., survey.switches),
                ("unmatched detections", 0., survey.unmatched),
                (
                    "unknown heights after occlusion",
                    1.,
                    survey.unknown_heights,
                ),
                (
                    "bases within three standard deviations",
                    12.,
                    survey.within_3sigma,
                ),
            ] {
                self.measure(12, name, "trees", Equal, expected, measured as f64);
            }
            self.measure(12, "grove position RMS", "m", AtMost, 1e-8, survey.rms_m);
            self.measure(
                12,
                "worst grove position error",
                "m",
                AtMost,
                1e-8,
                survey.worst_m,
            );
            self.measure(
                14,
                "original grove tree",
                "id",
                Equal,
                4.,
                beam.map(|b| b.tree as f64),
            );
            self.measure(
                13,
                "reusable offcut",
                "mm",
                Equal,
                192.,
                beam.map(|b| b.offcut_mm as f64),
            );
            self.measure(
                13,
                "bank mass",
                "g",
                Equal,
                19_200_000.,
                plan.map(|p| p.earth.bank_g as f64),
            );
        }
        Ok(())
    }

    fn learn(&mut self, study: &learning::Study, report: &learning::Report) -> &'static str {
        use learning::{Study, package, swing, training};
        use serde_json::Value;

        // Only fixed fixture labels and scalar measurements enter this index. Never
        // derive row counts or labels from the size or contents of a private trace.
        fn bit(value: bool) -> f64 {
            f64::from(u8::from(value))
        }

        fn total(values: &Value, size: usize) -> Option<f64> {
            let array = values.as_array().filter(|a| a.len() == size)?;
            array.iter().map(Value::as_f64).sum()
        }

        fn score(rows: &mut Rows, stage: u8, s: &Value, target: u8) {
            let peaks = s["peaks"].as_array();
            rows.measure(
                stage,
                "late swing reversals",
                "count",
                AtLeast,
                4.,
                peaks.map(|v| v.len() as f64),
            );
            let error = peaks.filter(|v| !v.is_empty()).and_then(|v| {
                v.iter().try_fold(0_f64, |worst, p| {
                    let angle = p["angle_deg"].as_f64()?.abs();
                    Some(worst.max((angle - f64::from(target)).abs()))
                })
            });
            rows.measure(stage, "maximum late peak error", "deg", AtMost, 2., error);
            rows.measure(
                stage,
                "maximum swing",
                "deg",
                AtMost,
                45.,
                s["max_deg"].as_f64(),
            );
            rows.measure(
                stage,
                "refused actions",
                "count",
                Equal,
                0.,
                s["rejected"].as_f64(),
            );
            rows.measure(
                stage,
                "terminal failure",
                "boolean",
                Equal,
                0.,
                s["terminal_failure"].as_bool().map(bit),
            );
        }

        // An infeasible controller can reproduce its actions exactly. Check
        // completion, the physical result and solver agreement independently.
        fn half_step(rows: &mut Rows, original: &Value, replay: &Value) {
            for (name, key, expected) in [
                ("half-step integration steps", "steps", 40_000.),
                ("half-step fixed decisions", "decisions", 1_000.),
                ("half-step refused actions", "rejected", 0.),
            ] {
                rows.measure(7, name, "count", Equal, expected, replay[key].as_f64());
            }
            let physical = replay["feasible"].as_bool();
            rows.measure(
                7,
                "half-step physical swing goal",
                "boolean",
                Equal,
                1.,
                physical.map(bit),
            );
            rows.measure(
                7,
                "same physical verdict at both resolutions",
                "boolean",
                Equal,
                1.,
                original["feasible"]
                    .as_bool()
                    .zip(physical)
                    .map(|(a, b)| bit(a == b)),
            );
            let peaks = original["peaks"].as_array().zip(replay["peaks"].as_array());
            rows.measure(
                7,
                "same reversal count at both resolutions",
                "boolean",
                Equal,
                1.,
                peaks.map(|(a, b)| bit(a.len() == b.len())),
            );
            // Track signed peaks at matching indices. A missing extremum
            // provides no displacement or timing measurement.
            for (name, key, unit) in [
                ("largest half-step peak change", "angle_deg", "deg"),
                ("largest half-step reversal time change", "at_s", "s"),
            ] {
                let largest = peaks
                    .filter(|(a, b)| !a.is_empty() && a.len() == b.len())
                    .and_then(|(a, b)| {
                        a.iter().zip(b).try_fold(0_f64, |worst, (p, q)| {
                            Some(worst.max((p[key].as_f64()? - q[key].as_f64()?).abs()))
                        })
                    });
                rows.measure(7, name, unit, AtMost, 0.001, largest);
            }
        }

        let data = &report.evidence;
        let number = |path: &str| data.pointer(path).and_then(Value::as_f64);
        let text_is = |path: &str, expected: &str| {
            data.pointer(path)
                .and_then(Value::as_str)
                .map(|s| bit(s == expected))
        };
        let boolean = |path: &str| data.pointer(path).and_then(Value::as_bool).map(bit);
        let count = |path: &str| {
            data.pointer(path)
                .and_then(Value::as_array)
                .map(|v| v.len() as f64)
        };
        let artifact = report.artifact.as_ref().is_some_and(|v| !v.is_empty());
        match study {
            Study::Demonstrate { target_degrees } => {
                score(self, 7, &data["reference"], *target_degrees);
                self.measure(
                    7,
                    "passive rest did not swing",
                    "boolean",
                    Equal,
                    0.,
                    boolean("/passive/feasible"),
                );
                self.measure(
                    7,
                    "reference accepted",
                    "boolean",
                    Equal,
                    1.,
                    boolean("/reference/feasible"),
                );
                self.measure(
                    7,
                    "captured actions",
                    "count",
                    Equal,
                    1000.,
                    count("/actions"),
                );
                half_step(self, &data["reference"], &data["half_step_replay"]);
                self.measure(
                    7,
                    "reference integration steps",
                    "count",
                    Equal,
                    20_000.,
                    number("/reference/steps"),
                );
                self.measure(
                    7,
                    "reference actions",
                    "decisions",
                    Equal,
                    1000.,
                    number("/reference/decisions"),
                );
                "Demonstration"
            }
            Study::Swing { .. } | Study::Resume { .. } => {
                let settings = match study {
                    Study::Swing {
                        epochs,
                        reinforcement,
                        ..
                    } => Some((*epochs, *reinforcement)),
                    Study::Resume { checkpoint } => training::Trainer::resume(checkpoint)
                        .ok()
                        .map(|t| t.settings()),
                    _ => None,
                };
                let reinforcement = settings.map(|(_, ppo)| ppo);
                self.measure(
                    7,
                    "training method matches request",
                    "boolean",
                    Equal,
                    1.,
                    reinforcement
                        .zip(data["reinforcement"].as_bool())
                        .map(|(requested, actual)| bit(requested == actual)),
                );
                self.flag(
                    7,
                    "checkpoint retained",
                    report.checkpoint.as_ref().is_some_and(|v| !v.is_empty()),
                );
                let block = &data["block_cost"];
                let completed = block["completed_epochs"].as_u64();
                self.measure(
                    7,
                    "completed epochs minus validation records",
                    "epochs",
                    Equal,
                    0.,
                    completed
                        .zip(count("/epochs"))
                        .map(|(n, seen)| n as f64 - seen),
                );
                self.measure(
                    7,
                    "regenerated demonstrations within dispatch",
                    "solver steps",
                    AtMost,
                    report.simulated_steps as f64,
                    number("/block_cost/regenerated_steps"),
                );
                if data["stopped"].as_bool() == Some(true) {
                    // A continuation can stop after validation but before the exam.
                    // Missing final measurements are intentional here.
                    self.flag(7, "no early export", report.artifact.is_none());
                    self.measure(
                        7,
                        "exam stays sealed between training blocks",
                        "boolean",
                        Equal,
                        1.,
                        data.as_object().map(|fields| {
                            bit([
                                "final_starts",
                                "passive",
                                "reference",
                                "learned",
                                "stress",
                                "regression",
                                "half_step_replay",
                                "recommended",
                            ]
                            .iter()
                            .all(|key| !fields.contains_key(*key)))
                        }),
                    );
                    self.measure(
                        7,
                        "training block incomplete",
                        "boolean",
                        Equal,
                        0.,
                        boolean("/block_cost/complete"),
                    );
                    return match reinforcement {
                        Some(true) => "Partial swing reinforcement (PPO)",
                        Some(false) => "Partial swing supervised",
                        None => "Partial swing training",
                    };
                }
                self.flag(9, "selected policy exported", artifact);
                if let Some((epochs, ppo)) = settings {
                    self.measure(
                        7,
                        "completed training epochs",
                        "epochs",
                        Equal,
                        f64::from(epochs),
                        completed.map(|n| n as f64),
                    );
                    if ppo {
                        self.measure(
                            7,
                            "retained stochastic training episode",
                            "boolean",
                            Equal,
                            1.,
                            data.get("rollout").map(|v| {
                                bit(training::RolloutEvidence::deserialize(v)
                                    .is_ok_and(|trace| trace.validate().is_ok()))
                            }),
                        );
                    }
                }
                self.measure(
                    7,
                    "all training epochs finished",
                    "epochs remaining",
                    Equal,
                    0.,
                    number("/block_cost/epochs_remaining"),
                );
                self.measure(
                    7,
                    "validation records cover all 48 starts",
                    "boolean",
                    Equal,
                    1.,
                    data["epochs"].as_array().and_then(|epochs| {
                        if !(1..=20).contains(&epochs.len()) {
                            return Some(0.);
                        }
                        epochs.iter().try_fold(1., |all, epoch| {
                            Some(all * bit(epoch["validation"]["trials"].as_u64()? == 48))
                        })
                    }),
                );
                // Reconstruct the cohort independently. A count alone cannot catch a
                // training or validation case copied into a 48-entry final report.
                let cohort = data["final_starts"].as_array();
                let frozen = settings.and_then(|(n, _)| training::final_starts(n).ok());
                let matches = cohort.zip(frozen.as_ref()).and_then(|(actual, expected)| {
                    if actual.len() != expected.len() {
                        return Some(0.);
                    }
                    actual.iter().zip(expected).try_fold(1., |all, (a, b)| {
                        let start = swing::Start::deserialize(a).ok()?;
                        Some(
                            all * bit(start.split == swing::Split::Final
                                && start.seed == b.seed
                                && start.target_degrees == b.target_degrees
                                && start.motion == b.motion),
                        )
                    })
                });
                self.measure(7, "frozen final cohort", "boolean", Equal, 1., matches);
                self.measure(
                    7,
                    "evaluation set",
                    "trials",
                    Equal,
                    48.,
                    number("/learned/trials"),
                );
                let successes = total(&data["learned"]["successes"], 3);
                self.measure(
                    7,
                    "three targets held out",
                    "successes",
                    Equal,
                    48.,
                    successes,
                );
                for (i, target) in swing::TARGETS.into_iter().enumerate() {
                    self.measure(
                        7,
                        &format!("held starts at {target} degrees"),
                        "successes",
                        Equal,
                        16.,
                        data["learned"]["successes"][i].as_f64(),
                    );
                    self.measure(
                        7,
                        &format!("rest regression at {target} degrees"),
                        "boolean",
                        Equal,
                        1.,
                        data["regression"][i][0]
                            .as_u64()
                            .zip(data["regression"][i][1]["feasible"].as_bool())
                            .map(|(t, ok)| bit(t == u64::from(target) && ok)),
                    );
                }
                self.measure(
                    7,
                    "passive final baseline",
                    "successes",
                    Equal,
                    0.,
                    total(&data["passive"]["successes"], 3),
                );
                self.measure(
                    7,
                    "matched energy reference",
                    "successes",
                    Equal,
                    48.,
                    total(&data["reference"]["successes"], 3),
                );
                self.measure(
                    7,
                    "autonomous trace actions",
                    "count",
                    Equal,
                    1000.,
                    count("/actions"),
                );
                half_step(self, &data["regression"][1][1], &data["half_step_replay"]);
                score(self, 7, &data["regression"][1][1], 20);
                self.measure(7, "stress variants", "count", Equal, 4., count("/stress"));
                for (i, name) in ["Delayed", "Heavy", "Gust", "Damped"]
                    .into_iter()
                    .enumerate()
                {
                    let case = &data["stress"][i];
                    self.measure(
                        7,
                        &format!("{name} stress coverage"),
                        "trials",
                        Equal,
                        48.,
                        case[0]
                            .as_str()
                            .zip(case[1]["trials"].as_f64())
                            .map(|(kind, n)| if kind == name { n } else { 0. }),
                    );
                }
                match reinforcement {
                    Some(true) => "Swing reinforcement (PPO)",
                    Some(false) => "Swing supervised",
                    None => "Swing training",
                }
            }
            Study::Replay {
                artifact: input,
                target_degrees,
            } if !learning::package::is_wind(input) => {
                // Open only the bounded native profile. A report cannot change the
                // expected period by rewriting its own timer or compatibility fields.
                let binding = package::Binding::default();
                let profile = package::Prepared::open(input)
                    .and_then(|p| p.compatibility(binding))
                    .ok();
                self.flag(
                    9,
                    "native package and golden vectors valid",
                    profile.is_some(),
                );
                if let Some(profile) = profile {
                    let period = profile.period_ns;
                    let horizon = swing::DECISIONS as u64 * swing::PERIOD_NS;
                    let decisions = horizon.div_ceil(period);
                    let stride = 200_000_000_u64.div_ceil(period);
                    for (name, unit, expected, observed) in [
                        ("deployed period", "ns", period, number("/period_ns")),
                        (
                            "deployed hold",
                            "steps",
                            profile.hold_steps,
                            number("/compatibility/hold_steps"),
                        ),
                        (
                            "deployed decisions",
                            "count",
                            decisions,
                            number("/score/decisions"),
                        ),
                        ("recorded requests", "count", decisions, count("/actions")),
                        (
                            "deployed integration",
                            "steps",
                            horizon / binding.step_ns,
                            number("/score/steps"),
                        ),
                        (
                            "sample spacing",
                            "periods",
                            stride,
                            number("/sample_stride"),
                        ),
                        (
                            "sampled decisions",
                            "count",
                            decisions.div_ceil(stride),
                            count("/samples"),
                        ),
                    ] {
                        self.measure(9, name, unit, Equal, expected as f64, observed);
                    }
                    let aligned = data["samples"].as_array().and_then(|samples| {
                        if samples.is_empty() || samples.len() > decisions.div_ceil(stride) as usize
                        {
                            return Some(0.);
                        }
                        samples.iter().enumerate().try_fold(1., |all, (i, frame)| {
                            let k = i as u64 * stride;
                            let at = k * period;
                            let action = data["actions"][k as usize].as_str()?;
                            Some(
                                all * bit(frame["at_ns"].as_u64()? == at
                                    && frame["duration_ns"].as_u64()? == period.min(horizon - at)
                                    && frame["requested"].as_str()? == action),
                            )
                        })
                    });
                    self.measure(9, "time-aligned actions", "boolean", Equal, 1., aligned);
                }
                score(self, 9, &data["score"], *target_degrees);
                self.measure(
                    9,
                    "deployed score feasible",
                    "boolean",
                    Equal,
                    1.,
                    boolean("/score/feasible"),
                );
                self.flag(
                    9,
                    "replay retains input artifact",
                    report.artifact.as_ref() == Some(input),
                );
                "Policy replay"
            }
            Study::Wind | Study::Replay { .. } => {
                self.flag(8, "exported rule", artifact);
                self.measure(
                    8,
                    "Karma decisions compared to prepared law",
                    "decisions",
                    Equal,
                    1500.,
                    number("/checked_karma_decisions"),
                );
                self.measure(
                    8,
                    "teacher required in deployment",
                    "boolean",
                    Equal,
                    0.,
                    boolean("/teacher_required"),
                );
                self.measure(
                    8,
                    "frozen rule period",
                    "ns",
                    Equal,
                    swing::PERIOD_NS as f64,
                    number("/rule/period_ns"),
                );
                let tests = data["reference_reversed_shifted"].as_array();
                self.measure(
                    8,
                    "reference, reversed and shifted",
                    "gusts",
                    Equal,
                    3.,
                    tests.map(|t| t.len() as f64),
                );
                self.measure(
                    8,
                    "frozen rule",
                    "successful gusts",
                    Equal,
                    3.,
                    tests.filter(|t| t.len() == 3).and_then(|t| {
                        t.iter()
                            .map(|v| v["feasible"].as_bool().map(bit))
                            .sum::<Option<f64>>()
                    }),
                );
                for (i, name) in ["reference", "reversed", "shifted"].into_iter().enumerate() {
                    let gust = &data["reference_reversed_shifted"][i];
                    let bound = |peak: &str, uncertainty: &str| {
                        Some(gust[peak].as_f64()?.abs() + gust[uncertainty].as_f64()?.abs())
                    };
                    self.measure(
                        8,
                        &format!("{name} deflection including uncertainty"),
                        "rad",
                        Below,
                        3_f64.to_radians(),
                        bound("angle_rad", "angle_bound"),
                    );
                    self.measure(
                        8,
                        &format!("{name} rate including uncertainty"),
                        "rad/s",
                        Below,
                        0.12,
                        bound("rate_rad_s", "rate_bound"),
                    );
                    self.measure(
                        8,
                        &format!("{name} free response"),
                        "boolean",
                        Equal,
                        1.,
                        gust["free"].as_bool().map(bit),
                    );
                }
                if let Study::Replay {
                    artifact: input, ..
                } = study
                {
                    self.flag(
                        9,
                        "replayed rule has same bytes",
                        report.artifact.as_ref() == Some(input),
                    );
                    "Karma replay"
                } else if data.get("edit").is_some() {
                    self.flag(8, "edit without refitting", data.get("search").is_none());
                    "Edited Karma rule"
                } else {
                    self.measure(
                        8,
                        "reference search",
                        "candidates",
                        Equal,
                        24.,
                        count("/search"),
                    );
                    self.measure(
                        8,
                        "teacher fit uses reference gust only",
                        "boolean",
                        Equal,
                        1.,
                        text_is("/distillation/evidence/teacher/fit_gust", "Reference"),
                    );
                    self.measure(
                        8,
                        "teacher observations for distillation",
                        "decisions",
                        Equal,
                        500.,
                        number("/distillation/evidence/teacher/distillation_samples"),
                    );
                    self.measure(
                        8,
                        "teacher gust cases",
                        "count",
                        Equal,
                        3.,
                        count("/distillation/evidence/teacher/reference_reversed_shifted"),
                    );
                    // An unrepresentable teacher has no deployed compact law. Do
                    // not substitute the source controller's successful evaluation.
                    self.measure(
                        8,
                        "distilled law training error",
                        "N m",
                        AtMost,
                        0.005,
                        number("/distillation/evidence/max_training_error_nm"),
                    );
                    self.measure(
                        8,
                        "distilled law gust cases",
                        "count",
                        Equal,
                        3.,
                        count("/distillation/evidence/reference_reversed_shifted"),
                    );
                    self.measure(
                        8,
                        "distilled law successful",
                        "boolean",
                        Equal,
                        1.,
                        boolean("/distillation/feasible"),
                    );
                    "Karma search"
                }
            }
            Study::ImportExample | Study::Import { .. } => {
                self.flag(9, "artifact retained", artifact);
                let expected_period = match study {
                    Study::Import { manifest, .. } => manifest.period_ns,
                    _ => swing::PERIOD_NS,
                };
                self.measure(
                    9,
                    "imported period",
                    "ns",
                    Equal,
                    expected_period as f64,
                    number("/compatibility/period_ns"),
                );
                self.measure(
                    9,
                    "imported hold duration",
                    "ns",
                    Equal,
                    expected_period as f64,
                    number("/compatibility/hold_steps")
                        .map(|steps| steps * package::Binding::default().step_ns as f64),
                );
                self.measure(
                    9,
                    "permitted latency below one period",
                    "ns",
                    Below,
                    expected_period as f64,
                    number("/compatibility/max_latency_ns"),
                );
                self.measure(
                    9,
                    "golden vectors supplied",
                    "count",
                    AtLeast,
                    1.,
                    count("/golden"),
                );
                self.measure(
                    9,
                    "observation only import",
                    "boolean",
                    Equal,
                    1.,
                    text_is("/mode", "observation only"),
                );
                "Policy import"
            }
            Study::Forecast { updates } => {
                self.measure(
                    10,
                    "forecast updates",
                    "count",
                    Equal,
                    f64::from(*updates),
                    number("/updates"),
                );
                self.measure(
                    10,
                    "particle capture and 72 validation plus 72 held eight-step windows",
                    "steps",
                    Equal,
                    32. * 16. + 2. * 72. * 8.,
                    report.simulated_steps as f64,
                );
                self.measure(
                    10,
                    "disjoint validation cohort",
                    "windows",
                    Equal,
                    72.,
                    number("/validation/windows"),
                );
                self.measure(10, "latent spread", "std", Above, 1e-6, number("/std"));
                self.measure(
                    10,
                    "held forecast length",
                    "latent states",
                    Equal,
                    8.,
                    count("/held_probe"),
                );
                self.measure(
                    10,
                    "forecast actions",
                    "count",
                    Equal,
                    8.,
                    count("/actions"),
                );
                // The held probe starts at trajectory 16, after all 16 training
                // trajectories. Verify the physical inputs without retaining them.
                let phase = 16_f32 * 0.73;
                let aligned = number("/held_start/0")
                    .zip(number("/held_start/1"))
                    .and_then(|(x, v)| {
                        let initial =
                            bit(x as f32 == phase.sin() * 0.7 && v as f32 == phase.cos() * 0.3);
                        (0_usize..8).try_fold(initial, |all, i| {
                            let actual = data["actions"][i][0].as_f64()? as f32;
                            Some(all * bit(actual == (phase + i as f32 * 0.31).sin() * 0.5))
                        })
                    });
                self.measure(
                    10,
                    "held trajectory input alignment",
                    "boolean",
                    Equal,
                    1.,
                    aligned,
                );
                for i in 0_usize..8 {
                    let horizon = i + 1;
                    self.measure(
                        10,
                        &format!("owner recurrence at horizon {horizon}"),
                        "state MSE",
                        Equal,
                        0.,
                        data["owner_mse"][i].as_f64(),
                    );
                    let physical = total(&data["position_velocity_mse"][i], 2);
                    self.measure(
                        10,
                        &format!("decoded vs linear at horizon {horizon}"),
                        "state MSE difference",
                        AtMost,
                        0.,
                        physical
                            .zip(data["linear_mse"][i].as_f64())
                            .map(|(sum, baseline)| sum * 0.5 - baseline),
                    );
                    self.measure(
                        10,
                        &format!("validation choice vs stronger baseline at horizon {horizon}"),
                        "state MSE difference",
                        AtMost,
                        0.,
                        data["chosen_state_mse"][i]
                            .as_f64()
                            .zip(data["linear_mse"][i].as_f64())
                            .zip(data["persistence_state_mse"][i].as_f64())
                            .map(|((chosen, direct), stationary)| chosen - direct.min(stationary)),
                    );
                }
                let delta = number("/latent_mse/7")
                    .zip(number("/persistence_latent_mse/7"))
                    .map(|(x, base)| x - base);
                self.measure(
                    10,
                    "horizon eight relative to persistence",
                    "latent MSE difference",
                    Below,
                    0.,
                    delta,
                );
                "Forecast"
            }
            Study::Bell => {
                for (label, path, expected) in [
                    (
                        "owner controls planning",
                        "/authority",
                        "exhaustive simulator",
                    ),
                    ("learned ranker in shadow", "/learned", "shadow only"),
                ] {
                    self.measure(10, label, "boolean", Equal, 1., text_is(path, expected));
                }
                self.measure(
                    10,
                    "initial predictions checked by owner",
                    "plans",
                    Equal,
                    19.,
                    count("/predicted_and_checked"),
                );
                self.measure(
                    10,
                    "exhaustive replans",
                    "count",
                    Equal,
                    100.,
                    number("/full_searches"),
                );
                self.measure(
                    10,
                    "applied bell decisions",
                    "count",
                    Equal,
                    100.,
                    count("/applied"),
                );
                self.measure(
                    10,
                    "owner decision horizon",
                    "ticks",
                    Equal,
                    100.,
                    number("/owner/tick"),
                );
                self.measure(
                    10,
                    "strike deadline",
                    "ms",
                    AtMost,
                    2000.,
                    number("/owner/first_strike_ms"),
                );
                self.measure(
                    10,
                    "owner strikes",
                    "count",
                    Equal,
                    1.,
                    number("/owner/strikes"),
                );
                self.measure(
                    10,
                    "owner contact",
                    "boolean",
                    Equal,
                    0.,
                    boolean("/owner/contact"),
                );
                self.measure(
                    10,
                    "grazing contact latent error",
                    "MSE",
                    Equal,
                    0.,
                    number("/contact_probe/latent_mse"),
                );
                self.measure(
                    10,
                    "grazing contact missed by predictor",
                    "boolean",
                    Equal,
                    1.,
                    boolean("/contact_probe/owner/contact")
                        .zip(boolean("/contact_probe/predicted/contact"))
                        .map(|(owner, prediction)| owner - prediction),
                );
                self.measure(
                    10,
                    "late plans checked for abstention",
                    "plans",
                    Equal,
                    3.,
                    count("/abstention_probe/checked"),
                );
                let probe = &data["abstention_probe"];
                let passed = || {
                    Some(bit(probe["abstained"].as_bool()?
                        && probe["command"].as_i64()? == 0
                        && probe["comparison"].get("owner")?.is_null()
                        && probe["start"]["tick"].as_u64()? == 99
                        && probe["settled"]["tick"].as_u64()? == 100
                        && probe["settled"]["strikes"].as_u64()? == 0
                        && !probe["settled"]["contact"].as_bool()?
                        && probe["checked"]
                            .as_array()?
                            .iter()
                            .all(|score| score["strikes"] == 0)))
                };
                self.measure(
                    10,
                    "no feasible strike and no impulse",
                    "boolean",
                    Equal,
                    1.,
                    passed(),
                );
                for (label, key) in [
                    ("calibration plans", "calibration"),
                    ("held plans", "held_out"),
                ] {
                    self.measure(
                        10,
                        label,
                        "count",
                        Equal,
                        76.,
                        total(&data[key]["counts"], 2),
                    );
                }
                self.measure(
                    10,
                    "held false-safe predictions",
                    "count",
                    Equal,
                    0.,
                    number("/held_out/false_safe"),
                );
                self.measure(
                    10,
                    "held event recall",
                    "fraction",
                    Equal,
                    1.,
                    number("/event_calibration/held_recall"),
                );
                self.measure(
                    10,
                    "held Brier score upper bound",
                    "squared probability error",
                    AtMost,
                    1.,
                    number("/event_calibration/held_brier_score"),
                );
                self.measure(
                    10,
                    "held Brier vs frozen validation rate",
                    "squared probability error difference",
                    Below,
                    0.,
                    number("/event_calibration/held_brier_score")
                        .zip(number("/event_calibration/held_base_rate_brier"))
                        .map(|(ranker, baseline)| ranker - baseline),
                );
                self.measure(
                    10,
                    "held clearance error",
                    "rad MAE",
                    AtLeast,
                    0.,
                    number("/event_calibration/held_clearance_mae_rad"),
                );
                self.measure(
                    10,
                    "shortlist lost feasible plan",
                    "replans",
                    Equal,
                    0.,
                    number("/shortlist_missed"),
                );
                self.measure(
                    10,
                    "shortlist strike delay",
                    "ms",
                    Equal,
                    0.,
                    number("/shortlist_regret_ms"),
                );
                self.measure(
                    10,
                    "shortlist verification savings",
                    "solver steps",
                    Above,
                    0.,
                    number("/owner_search_steps")
                        .zip(number("/shortlist_verification_steps"))
                        .map(|(all, short)| all - short),
                );
                "Bell"
            }
        }
    }
}

impl Matrix {
    /// Validate aggregate counts and the declared numeric verdicts on reopen.
    /// Evidence itself must still be replayed from the corresponding retained input.
    pub fn reopen(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > LIMIT {
            return Err("Measurement index exceeds limit".into());
        }
        let index: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        index.bytes()?;
        let mut expected = Self::new(&index.implementation_revision);
        for (i, trial) in index.trials.iter().enumerate() {
            let prior = index.trials[..i]
                .iter()
                .rev()
                .find(|r| r.ticket.task == trial.ticket.task);
            if trial.operation != worker::NAME
                || trial.ticket.trial == 0
                || trial.trace_bytes > 32 << 20
                || trial.repeated_trace != prior.map(|r| r.trace_digest == trial.trace_digest)
                || trial.measurements.is_empty()
            {
                return Err("Invalid trial record".into());
            }
            for row in &trial.measurements {
                if !(1..=16).contains(&row.stage) || row.absolute_tolerance != 0. {
                    return Err("Invalid measurement stage or tolerance".into());
                }
                if row.relation.compare(row.expected, row.observed) != row.verdict {
                    return Err("Invalid numeric verdict".into());
                }
                let stage = &mut expected.coverage[usize::from(row.stage) - 1];
                match row.verdict {
                    Verdict::Pass => stage.passing_measurements += 1,
                    Verdict::Fail => stage.failing_measurements += 1,
                    Verdict::Unmeasured => stage.unmeasured += 1,
                }
            }
        }
        if encode(&expected.coverage)? != encode(&index.coverage)?
            || encode(&expected.engineering)? != encode(&index.engineering)?
            || expected.recovery != index.recovery
            || expected.implementation_revision != index.implementation_revision
        {
            return Err("Unexpected coverage or capability claims".into());
        }
        Ok(index)
    }
}

#[cfg(test)]
fn row<'a>(rows: &'a Rows, label: &str) -> &'a Measurement {
    rows.0.iter().find(|r| r.reference == label).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture() -> Capture {
        capture_subject(Subject::Tank)
    }

    fn capture_subject(subject: Subject) -> Capture {
        let draft = subject.draft();
        let task = subject.resolve(draft.clone()).unwrap().id().unwrap();
        let input = worker::InputData {
            subject,
            draft,
            ticket: goals::Ticket {
                task,
                epoch: 1,
                trial: 1,
            },
        };
        let report = worker::run(&input, || false).unwrap();
        Capture {
            input,
            report,
            elapsed_ms: 12,
            enforcement: "fixture".into(),
        }
    }

    #[test]
    fn reopened_hillside_separates_feasible_designs_from_frontier_and_checks_the_cut() {
        let capture = capture_subject(Subject::Site(Box::default()));
        let Evidence::Site(site) = &capture.report.evidence else { unreachable!() };
        assert!(site.alternatives.len() >= 2);
        let mut current = Matrix::new("current");
        current.record(&capture).unwrap();
        let current = Matrix::reopen(&current.bytes().unwrap()).unwrap();
        current.validate_latest(&capture).unwrap();
        let rows = Rows(current.trials[0].measurements.clone());
        assert_eq!(row(&rows, "feasible layouts").observed, Some(site.alternatives.len() as f64));
        assert_eq!(row(&rows, "nondominated layouts").observed, Some(site.frontier.len() as f64));
        assert_eq!(row(&rows, "distinct feasible synthetic layouts").verdict, Verdict::Pass);
        assert!(rows.0.iter().filter(|r| r.stage == 13).all(|r| r.verdict == Verdict::Pass));
        assert_eq!(row(&rows, "ridge offcut mass").observed, Some(960.));

        let mut prior = Matrix::new("retained");
        prior.schema = 1;
        prior.record(&capture).unwrap();
        let mut prior = Matrix::reopen(&prior.bytes().unwrap()).unwrap();
        prior.validate_latest(&capture).unwrap();
        let old = Rows(prior.trials[0].measurements.clone());
        assert_eq!(row(&old, "feasible layouts").observed, Some(site.frontier.len() as f64));
        prior.schema = SCHEMA;
        assert!(prior.validate_latest(&capture).is_err());
    }

    #[test]
    fn visit_checks_physical_delivery_independently_of_requested_override_edges() {
        let capture = capture_subject(Subject::room(runtime::Will::Welcome));
        let Evidence::Room(mut comparison) = capture.report.evidence else { unreachable!() };
        let mut rows = Rows::default();
        rows.visit(&comparison, SCHEMA);
        assert!(rows.0.iter().filter(|r| r.stage == 2).all(|r| r.verdict == Verdict::Pass));
        comparison.actual.visit.driver_rises_ns.push(3_000_000_000);
        let mut rows = Rows::default();
        rows.visit(&comparison, SCHEMA);
        assert_eq!(row(&rows, "masked firmware rise at three seconds").verdict, Verdict::Fail);
        assert_eq!(row(&rows, "four flash pairs at 100 ms intervals").verdict, Verdict::Pass);
    }

    #[test]
    fn headless_evidence_survives_reopen_without_closing_native_gaps() {
        let mut matrix = Matrix::new("test");
        let mut c = capture();
        matrix.record(&c).unwrap();
        c.elapsed_ms += 2;
        matrix.record(&c).unwrap();
        let loaded = Matrix::reopen(&matrix.bytes().unwrap()).unwrap();
        assert_eq!(loaded.trials[1].repeated_trace, Some(true));
        assert_eq!(
            loaded.trials[1].trace_digest,
            super::super::digest(&encode(&c.report.evidence).unwrap())
        );
        assert_eq!(loaded.coverage[14].passing_measurements, 26);
        assert!(
            loaded
                .coverage
                .iter()
                .all(|s| s.native == Verdict::Unmeasured
                    && s.physical == Verdict::Unmeasured
                    && s.target_scene == Verdict::Unmeasured
                    && !s.open.is_empty())
        );
        assert_eq!(loaded.coverage[10].passing_measurements, 0);
    }

    #[test]
    fn adverse_reading_outweighs_reported_feasibility_and_survives_export() {
        let mut matrix = Matrix::new("test");
        let mut c = capture();
        c.report.feasible = true;
        if let Evidence::Tank(tanks) = &mut c.report.evidence {
            tanks[5].at_90_l = 0;
        }
        matrix.record(&c).unwrap();
        let mut loaded = Matrix::reopen(&matrix.bytes().unwrap()).unwrap();
        assert_eq!(loaded.coverage[14].failing_measurements, 1);
        loaded.coverage[14].native = Verdict::Pass;
        assert!(Matrix::reopen(&encode(&loaded).unwrap()).is_err());
    }

    #[test]
    fn rejects_wrong_ticket_or_evidence_without_partial_record() {
        let mut matrix = Matrix::new("test");
        let mut c = capture();
        let before = matrix.bytes().unwrap();
        c.report.ticket.trial = 0;
        assert!(matrix.record(&c).is_err());
        c.report.ticket = c.input.ticket;
        c.report.source[0] ^= 1;
        assert!(matrix.record(&c).is_err());
        assert_eq!(before, matrix.bytes().unwrap());
    }
}

#[cfg(test)]
mod learning_rows {
    use super::*;
    use learning::{Report, Study, package, training};
    use serde_json::{Value, json};

    fn observe(study: &Study, report: &Report) -> Rows {
        let mut rows = Rows::default();
        rows.learn(study, report);
        // Matrix::record adds budget checks in addition to the fixture checks.
        assert!(rows.0.len() + 3 <= CHECKS);
        rows
    }

    fn report(evidence: Value) -> Report {
        Report {
            summary: String::from("private trial"),
            feasible: true,
            simulated_steps: 0,
            evidence,
            artifact: None,
            checkpoint: None,
        }
    }

    #[test]
    fn deployed_count_comes_from_the_import_and_includes_the_last_partial_period() {
        for (period, expected) in [(50_000_000_u64, 400.), (75_000_000, 267.)] {
            let (mut manifest, payload) = package::affine_example();
            manifest.period_ns = period;
            let study = Study::Import { manifest, payload };
            let loaded = learning::run(study.clone(), || false).unwrap();
            let rows = observe(&study, &loaded);
            assert_eq!(row(&rows, "imported hold duration").verdict, Verdict::Pass);
            let replay = Study::Replay {
                artifact: loaded.artifact.unwrap(),
                target_degrees: 20,
            };
            let mut run = learning::run(replay.clone(), || false).unwrap();
            let rows = observe(&replay, &run);
            let count = row(&rows, "deployed decisions");
            assert_eq!(count.observed, Some(expected));
            assert_eq!(count.verdict, Verdict::Pass);
            assert_eq!(row(&rows, "time-aligned actions").verdict, Verdict::Pass);
            run.evidence["period_ns"] = json!(20_000_000);
            run.evidence["score"]["decisions"] = json!(1000);
            let changed = observe(&replay, &run);
            assert_eq!(row(&changed, "deployed period").verdict, Verdict::Fail);
            assert_eq!(row(&changed, "deployed decisions").verdict, Verdict::Fail);
        }
    }

    #[test]
    fn short_hand_lesson_and_tied_import_cannot_claim_zero_peak_error_at_rest() {
        let mut hand = learning::teaching::Lesson::default();
        hand.press(1, 10).unwrap();
        hand.press(0, 15).unwrap();
        hand.press(-1, 10).unwrap();
        let pupil = learning::teaching::teach(&hand, || false).unwrap();
        assert_eq!(pupil.evidence["fit"]["histogram"], json!([15, 10, 10]));
        assert!(!pupil.feasible);
        let import = learning::run(Study::ImportExample, || false).unwrap();
        assert!(import.feasible);
        for candidate in [pupil, import] {
            let study = Study::Replay {
                artifact: candidate.artifact.unwrap(),
                target_degrees: 20,
            };
            let run = learning::run(study.clone(), || false).unwrap();
            assert!(!run.feasible);
            assert_eq!(run.simulated_steps, 20_000);
            assert_eq!(run.evidence["actions"], json!(vec!["Pass"; 1000]));
            assert_eq!(
                run.evidence["peak_error_unavailable"],
                "Policy passed at every decision from rest"
            );
            let rows = observe(&study, &run);
            assert_eq!(row(&rows, "maximum swing").observed, Some(0.));
            assert_eq!(row(&rows, "late swing reversals").verdict, Verdict::Fail);
            let error = row(&rows, "maximum late peak error");
            assert_eq!(error.verdict, Verdict::Unmeasured);
            assert_eq!(error.observed, None);
        }
    }

    #[test]
    fn a_paused_block_cannot_disclose_the_exam_or_publish_a_policy() {
        let study = Study::Swing {
            seed: 7,
            epochs: 2,
            reinforcement: false,
        };
        let mut paused = learning::run(study.clone(), || true).unwrap();
        let label = "exam stays sealed between training blocks";
        let rows = observe(&study, &paused);
        assert_eq!(row(&rows, label).verdict, Verdict::Pass);
        assert!(!rows.0.iter().any(|r| r.reference == "evaluation set"));
        paused.evidence["final_starts"] = json!([]);
        paused.artifact = Some(vec![1]);
        let leaked = observe(&study, &paused);
        assert_eq!(row(&leaked, label).verdict, Verdict::Fail);
        assert_eq!(row(&leaked, "no early export").verdict, Verdict::Fail);
    }

    #[test]
    fn an_infeasible_swing_can_replay_all_actions_at_both_resolutions() {
        let score = json!({
            "steps": 20_000, "decisions": 1_000, "rejected": 0, "feasible": false,
            "peaks": [{"angle_deg": 4., "at_s": 13.5}]
        });
        let mut run = report(json!({
            "regression": [[10, null], [20, score], [30, null]],
            "half_step_replay": score, "reinforcement": true,
        }));
        run.evidence["half_step_replay"]["steps"] = json!(40_000);
        let study = Study::Swing {
            seed: 7,
            epochs: 4,
            reinforcement: true,
        };
        let mut rows = Rows::default();
        assert_eq!(rows.learn(&study, &run), "Swing reinforcement (PPO)");
        for label in [
            "half-step fixed decisions",
            "half-step integration steps",
            "half-step refused actions",
            "same physical verdict at both resolutions",
            "largest half-step peak change",
            "largest half-step reversal time change",
        ] {
            assert_eq!(row(&rows, label).verdict, Verdict::Pass);
        }
        assert_eq!(
            row(&rows, "half-step physical swing goal").verdict,
            Verdict::Fail
        );
        assert_eq!(row(&rows, "maximum late peak error").verdict, Verdict::Fail);
        run.evidence["half_step_replay"]["peaks"][0]["angle_deg"] = json!(-4.);
        run.evidence["half_step_replay"]["decisions"] = json!(999);
        let changed = observe(&study, &run);
        assert_eq!(
            row(&changed, "largest half-step peak change").verdict,
            Verdict::Fail
        );
        assert_eq!(
            row(&changed, "half-step fixed decisions").verdict,
            Verdict::Fail
        );
    }

    #[test]
    fn resumed_swing_method_comes_from_the_checkpoint() {
        for (reinforcement, expected) in [
            (true, "Partial swing reinforcement (PPO)"),
            (false, "Partial swing supervised"),
        ] {
            let mut run = training::Trainer::new(7, 4, reinforcement)
                .unwrap()
                .run(&|| true)
                .unwrap();
            let study = Study::Resume {
                checkpoint: run.checkpoint.clone().unwrap(),
            };
            let mut rows = Rows::default();
            assert_eq!(rows.learn(&study, &run), expected);
            let label = "training method matches request";
            assert_eq!(row(&rows, label).verdict, Verdict::Pass);
            run.evidence["reinforcement"] = json!(!reinforcement);
            assert_eq!(row(&observe(&study, &run), label).verdict, Verdict::Fail);
        }
    }

    #[test]
    fn duplicated_training_start_fails_even_if_the_success_count_is_perfect() {
        let study = Study::Swing {
            seed: 9,
            epochs: 2,
            reinforcement: true,
        };
        let mut run = report(json!({
            "final_starts": training::final_starts(2).unwrap(),
            "learned": {"trials": 48, "successes": [16,16,16]},
        }));
        let label = "frozen final cohort";
        assert_eq!(row(&observe(&study, &run), label).verdict, Verdict::Pass);
        let mut substitute = training::starts(learning::swing::Split::Train)[0];
        substitute.split = learning::swing::Split::Final;
        run.evidence["final_starts"][0] = json!(substitute);
        let rows = observe(&study, &run);
        assert_eq!(row(&rows, label).verdict, Verdict::Fail);
        assert_eq!(row(&rows, "three targets held out").verdict, Verdict::Pass);
    }

    #[test]
    fn incomplete_evidence_never_becomes_zero_error_or_an_indexed_private_trace() {
        let missing = report(Value::Null);
        for (study, label) in [
            (
                Study::Demonstrate { target_degrees: 20 },
                "maximum late peak error",
            ),
            (Study::ImportExample, "observation only import"),
            (Study::Wind, "frozen rule"),
            (
                Study::Forecast { updates: 2 },
                "owner recurrence at horizon 8",
            ),
            (Study::Bell, "held event recall"),
        ] {
            let rows = observe(&study, &missing);
            assert_eq!(row(&rows, label).verdict, Verdict::Unmeasured);
        }
        let malformed = report(json!({
            "reference_reversed_shifted":[{"feasible":true}, null, {"feasible":true}],
            "distillation":{"evidence":{"teacher":{"fit_gust":"private input"}}},
            "search":vec![0; 1000],
        }));
        let rows = observe(&Study::Wind, &malformed);
        assert_eq!(row(&rows, "frozen rule").verdict, Verdict::Unmeasured);
        assert_eq!(row(&rows, "reference search").verdict, Verdict::Fail);
        assert!(!serde_json::to_string(&rows.0).unwrap().contains("private"));
    }

    #[test]
    fn held_forecast_and_shadow_bell_use_independent_owner_evidence() {
        let study = Study::Forecast { updates: 2 };
        let mut run = learning::run(study.clone(), || false).unwrap();
        let label = "held trajectory input alignment";
        let rows = observe(&study, &run);
        assert_eq!(row(&rows, label).verdict, Verdict::Pass);
        assert_eq!(
            row(&rows, "owner recurrence at horizon 8").verdict,
            Verdict::Pass
        );
        let choice = "validation choice vs stronger baseline at horizon 8";
        assert_eq!(row(&rows, choice).verdict, Verdict::Pass);
        run.evidence["chosen_state_mse"][7] = json!(1.);
        assert_eq!(row(&observe(&study, &run), choice).verdict, Verdict::Fail);
        run.evidence["actions"][0][0] = json!(1.);
        assert_eq!(row(&observe(&study, &run), label).verdict, Verdict::Fail);

        let bell = report(json!({
            "authority":"exhaustive simulator", "learned":"shadow only",
            "owner":{"strikes":1, "contact":true},
            "held_out":{"counts":[12,64], "false_safe":2},
            "event_calibration":{"held_recall":null},
        }));
        let rows = observe(&Study::Bell, &bell);
        assert_eq!(row(&rows, "held plans").verdict, Verdict::Pass);
        assert_eq!(row(&rows, "owner contact").verdict, Verdict::Fail);
        assert_eq!(
            row(&rows, "held false-safe predictions").verdict,
            Verdict::Fail
        );
        assert_eq!(row(&rows, "held event recall").verdict, Verdict::Unmeasured);
    }
}
