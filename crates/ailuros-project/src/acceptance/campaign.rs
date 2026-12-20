//! Physical acceptance. The only way to start an interval is an explicit
//! local action. Archives contain plans and completed operator observations.
pub mod component;
pub mod correction;
pub mod dossier;
pub mod safety;
pub mod sequence;
use super::Limit;
use crate::{
    check::Status,
    session::{Session, sha256_hex},
};
use lince_ailuros_package::manifest::Role;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

pub const PLANS: &str = "requirements/acceptance/";
pub const RUNS: &str = "evidence/acceptance/";
pub type Pins = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Desk,
    Mobile,
    Repaired,
    HeldOut,
}
impl Mode {
    pub const ALL: [Self; 4] = [Self::Desk, Self::Mobile, Self::Repaired, Self::HeldOut];
    pub fn label(self) -> &'static str {
        match self {
            Self::Desk => "desk",
            Self::Mobile => "mobile",
            Self::Repaired => "repaired",
            Self::HeldOut => "held-out",
        }
    }
    pub fn read(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|c| c.label() == name)
            .ok_or("Choose desk, mobile, repaired or held-out.".into())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub serial: String,
    pub design: String,
    pub installed: u64,
    pub exchange: usize,
    pub calibration: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub project: String,
    pub configuration: String,
    pub revision: String,
    pub units: BTreeMap<String, Unit>,
    pub firmware: Pins,
    pub inputs: Pins,
}
impl Build {
    pub fn details(&self) -> String {
        let mut v = vec![format!(
            "{} in {} · revision {}",
            self.configuration, self.project, self.revision
        )];
        for (seat, u) in &self.units {
            v.push(format!(
                "{} · {} at {} since {} · installation {} · calibration {}",
                u.design,
                u.serial,
                seat,
                u.installed,
                u.exchange.saturating_add(1),
                u.calibration.as_deref().unwrap_or("missing")
            ));
        }
        for (seat, version) in &self.firmware {
            v.push(format!("Firmware {seat} · {version}"))
        }
        v.join("\n")
    }
    pub fn unit(&self, name: &str) -> Result<(&str, &Unit), String> {
        self.units
            .iter()
            .find(|(_, u)| u.serial == name)
            .map(|(k, u)| (k.as_str(), u))
            .ok_or_else(|| format!("Fit unit {name} to this configuration first."))
    }
    /// The observed serial must still occupy the same installation interval.
    /// A removal and refit of the same serial starts a different interval.
    pub fn fitted(&self, s: &Session, serial: &str) -> Result<&str, String> {
        let (place, observed) = self.unit(serial)?;
        let slot = s.scene().installed_at(serial)
            .ok_or_else(|| format!("Keep the observed unit {serial} fitted."))?;
        if self.project != s.project().0
            || slot.to_string() != place
            || s.installation_key(slot) != Some((observed.installed, observed.exchange))
            || s.service_phase(slot).map_err(|e| e.to_string())?.is_some_and(|p| !p.in_service())
        {
            return Err(format!("Use an observation of the current fitting of {serial} in service."));
        }
        Ok(place)
    }
    pub fn current(&self, s: &Session) -> Result<(), String> {
        if self.project != s.project().0 {
            return Err("Choose this project's configuration.".into());
        }
        for (path, hash) in &self.inputs {
            if s.sources().get(path).map(|x| &x.digest) != Some(hash) {
                return Err(format!(
                    "{path} changed after revision {}. Freeze a new trial.",
                    self.revision
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    Hard,
    Statistical,
    Residual,
}
impl Basis {
    pub fn word(self) -> &'static str {
        match self {
            Self::Hard => "hard tolerance",
            Self::Statistical => "statistical interval",
            Self::Residual => "solver residual",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Measure {
    Peak,
    Minimum,
    Last,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub quantity: String,
    pub unit: String,
    pub limit: Limit,
    pub method: String,
    pub measure: Measure,
    pub basis: Basis,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Prediction {
    pub interval: [f64; 2],
    pub basis: Basis,
    pub source: String,
    pub solver: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub id: String,
    pub digest: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub id: String,
    pub mode: Mode,
    pub build: Build,
    pub course: String,
    pub workload: String,
    pub surface: String,
    pub calibration_surface: String,
    pub held_out: String,
    pub sensor: String,
    pub calibration: String,
    pub procedure: String,
    pub rule: Rule,
    pub prediction: Option<Prediction>,
    pub predecessor: Option<Link>,
    pub repeat: Option<sequence::Repeat>,
    pub safety: Option<safety::Safeguards>,
}
pub fn name(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Use 1–80 letters, digits, hyphens or underscores for a record name.".into());
    }
    Ok(())
}
pub fn label(field: &str, s: &str) -> Result<(), String> {
    if s.trim().is_empty() || s != s.trim() || s.len() > 2048 || s.chars().any(char::is_control) {
        return Err(format!("Identify {field} in one line."));
    }
    Ok(())
}
impl Plan {
    pub fn path(id: &str) -> String {
        format!("{PLANS}{id}.json")
    }
    pub fn validate(&self) -> Result<(), String> {
        name(&self.id)?;
        for (field, value) in [
            ("the project", &self.build.project),
            ("the revision", &self.build.revision),
            ("the configuration", &self.build.configuration),
            ("the course", &self.course),
            ("the workload", &self.workload),
            ("the surface or payload", &self.surface),
            ("calibration conditions", &self.calibration_surface),
            ("a held-out surface or payload", &self.held_out),
            ("the sensor", &self.sensor),
            ("the calibration", &self.calibration),
            ("the procedure", &self.procedure),
            ("the quantity", &self.rule.quantity),
            ("the unit", &self.rule.unit),
            ("the measurement method", &self.rule.method),
        ] {
            label(field, value)?
        }
        if self.build.units.is_empty()
            || self.build.inputs.is_empty()
            || self
                .build
                .units
                .values()
                .map(|u| &u.serial)
                .collect::<BTreeSet<_>>()
                .len()
                != self.build.units.len()
        {
            return Err("Identify the installed units at distinct placements.".into());
        }
        let (_, sensor) = self.build.unit(&self.sensor)?;
        if sensor.calibration.is_none() {
            return Err(format!(
                "Calibrate the installation of {} before freezing the trial.",
                self.sensor
            ));
        }
        if !self.rule.limit.valid() || self.rule.basis == Basis::Residual {
            return Err("Give an ordered finite limit and a physical measurement method. Solver residuals are predictions only.".into());
        }
        if self
            .held_out
            .eq_ignore_ascii_case(&self.calibration_surface)
            || self.surface.eq_ignore_ascii_case(&self.held_out) != (self.mode == Mode::HeldOut)
        {
            return Err("Reserve a different load or surface for the held-out trial only.".into());
        }
        if let Some(predicted) = &self.prediction {
            label("the model or calculation", &predicted.source)?;
            if let Some(job) = &predicted.solver {
                name(
                    job.strip_prefix("job.")
                        .ok_or("Use a project solver capability such as job.motion.")?,
                )?;
            }
            let [a, b] = predicted.interval;
            if !a.is_finite() || !b.is_finite() || a > b {
                return Err("Order the predicted interval from low to high.".into());
            }
        }
        if self.mode != Mode::Desk && (self.prediction.is_none() || self.repeat.is_none()) {
            return Err(
                "Moving trials need a prediction, a prior workload and two identified pods.".into(),
            );
        }
        if self.mode == Mode::Desk {
            if self.safety.is_some() {
                return Err("A desk trial cannot stand in for a moving stop review.".into());
            }
        } else {
            self.safety
                .as_ref()
                .ok_or("Review controller faults and human stop for this trial.")?
                .check(self)?;
        }
        if let Some(prev) = &self.predecessor {
            name(&prev.id)?;
            if prev.id == self.id || prev.digest.len() != 64 {
                return Err("Use a different, pinned plan for the earlier comparison.".into());
            }
        }
        Ok(())
    }
    pub fn details(&self) -> String {
        let c = &self.rule;
        let mut lines = vec![
            format!(
                "{} · {} · {:?} {} · {}",
                self.mode.label(),
                self.id,
                c.measure,
                c.quantity,
                c.limit.text(&c.unit)
            ),
            self.build.details(),
            format!(
                "Course {} · workload {} · {} · held out {}",
                self.course, self.workload, self.surface, self.held_out
            ),
            format!(
                "Sensor {} · {} on {} · {} · {} · {}",
                self.sensor,
                self.calibration,
                self.calibration_surface,
                self.procedure,
                c.method,
                c.basis.word()
            ),
        ];
        if let Some(p) = &self.prediction {
            lines.push(format!(
                "Prediction {}…{} {} · {} · {}",
                p.interval[0],
                p.interval[1],
                c.unit,
                p.basis.word(),
                p.source
            ))
        }
        if let Some(job) = self.prediction.as_ref().and_then(|p| p.solver.as_ref()) {
            lines.push(format!("Solver needed for a new run · {job}"))
        }
        if let Some(p) = &self.predecessor {
            lines.push(format!("New comparison of {} · {}", p.id, p.digest))
        }
        if let Some(safety) = &self.safety {
            lines.push(safety.summary())
        }
        if let Some(r) = &self.repeat {
            lines.push(format!(
                "Prior run {} · left {} · right {} · drawing {}",
                r.previous.id, r.left, r.right, r.drawing
            ));
        }
        lines.join("\n")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub ns: u64,
    pub value: f64,
    pub error: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub id: String,
    pub plan: Link,
    pub operator: String,
    pub recorded: String,
    pub instrument: String,
    pub actual: String,
    pub duration_ns: u64,
    pub trace: Vec<Sample>,
}
impl Run {
    pub fn path(id: &str) -> String {
        format!("{RUNS}{id}.json")
    }
    pub fn validate(&self) -> Result<(), String> {
        name(&self.id)?;
        name(&self.plan.id)?;
        for (key, v) in [
            ("the operator", &self.operator),
            ("the dated session", &self.recorded),
            ("actual conditions", &self.actual),
            ("the instrument", &self.instrument),
        ] {
            label(key, v)?
        }
        if self.plan.digest.len() != 64
            || self.duration_ns == 0
            || self.trace.is_empty()
            || self.trace.len() > 100_000
            || self.trace.windows(2).any(|w| w[0].ns >= w[1].ns)
            || self.trace.iter().any(|s| {
                s.ns > self.duration_ns
                    || s.error < 0.
                    || !(s.value + s.error).is_finite()
                    || !(s.value - s.error).is_finite()
            })
        {
            return Err("Supply a nonempty trace in increasing ns within the stopped interval, with a nonnegative uncertainty on every value.".into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<T> {
    schema: String,
    body: T,
}
pub fn read<T: DeserializeOwned>(
    s: &Session,
    path: &str,
    schema: &str,
    role: Role,
) -> Result<(T, String), String> {
    let input = s
        .sources()
        .get(path)
        .ok_or_else(|| format!("Missing {path}"))?;
    if input.role != role || input.bytes.len() > 16 * 1024 * 1024 {
        return Err(format!("Unexpected role or length for {path}"));
    }
    let entry: Entry<T> =
        serde_json::from_slice(&input.bytes).map_err(|e| format!("{path} · {e}"))?;
    if entry.schema != schema || input.digest != sha256_hex(&input.bytes) {
        return Err(format!("Review the schema or digest of {path}"));
    }
    Ok((entry.body, input.digest.clone()))
}
pub fn keep<T: Serialize>(
    s: &mut Session,
    path: &str,
    schema: &str,
    role: Role,
    body: &T,
) -> Result<(), String> {
    if s.bytes_of(path).is_some() {
        return Err(format!(
            "Keep the earlier record {path}. Choose a new name."
        ));
    }
    let bytes = serde_json::to_vec_pretty(&Entry {
        schema: schema.to_owned(),
        body,
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("This record exceeds 16 MiB.".into());
    }
    s.stage_source(path, bytes, role).map_err(|e| e.to_string())
}
const AGREED: &str = "ailuros.acceptance/1";
const MEASURED: &str = "ailuros.acceptance-observation/1";

pub fn plan(s: &Session, id: &str) -> Result<(Plan, Link), String> {
    name(id)?;
    let (p, digest) = read::<Plan>(s, &Plan::path(id), AGREED, Role::Source)?;
    p.validate()?;
    if p.id != id || p.build.project != s.project().0 {
        return Err(format!("Wrong identity for acceptance plan {id}"));
    }
    Ok((
        p,
        Link {
            id: id.into(),
            digest,
        },
    ))
}
pub fn observation(s: &Session, id: &str) -> Result<(Run, Plan), String> {
    name(id)?;
    let (r, _) = read::<Run>(s, &Run::path(id), MEASURED, Role::Evidence)?;
    r.validate()?;
    let (p, key) = plan(s, &r.plan.id)?;
    if r.id != id || key != r.plan {
        return Err(format!(
            "Plan or identity of {id} differs from its original revision."
        ));
    }
    Ok((r, p))
}
pub fn freeze(s: &mut Session, p: &Plan) -> Result<String, String> {
    p.validate()?;
    p.build.current(s)?;
    sequence::ready(s, p)?;
    if let Some(old) = &p.predecessor {
        let (prior, link) = plan(s, &old.id)?;
        if *old != link
            || prior.rule.quantity != p.rule.quantity
            || prior.rule.unit != p.rule.unit
            || prior.mode != p.mode
            || prior.build.revision == p.build.revision
        {
            return Err(
                "Freeze the new comparison on a new revision, keeping the quantity, unit and mode."
                    .into(),
            );
        }
    }
    let path = Plan::path(&p.id);
    keep(s, &path, AGREED, Role::Source, p)?;
    Ok(format!("Frozen {path} · unrun"))
}
pub fn record(s: &mut Session, r: &Run) -> Result<String, String> {
    r.validate()?;
    let (p, k) = plan(s, &r.plan.id)?;
    if k != r.plan {
        return Err("The agreed criteria changed during the interval.".into());
    }
    p.build.current(s)?;
    sequence::ready(s, &p)?;
    let path = Run::path(&r.id);
    keep(s, &path, MEASURED, Role::Evidence, r)?;
    Ok(format!(
        "Retained {path} · {}",
        decide(&p, Some(r)).summary(&p)
    ))
}
pub fn ids<'a>(s: &'a Session, root: &'a str) -> impl Iterator<Item = &'a str> {
    s.sources()
        .keys()
        .filter_map(move |key| key.strip_prefix(root)?.strip_suffix(".json"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub status: Status,
    pub interval: Option<[f64; 2]>,
    /// Samples setting the lower and upper endpoints of the derived interval.
    pub indices: Option<[usize; 2]>,
}
impl Decision {
    pub fn summary(&self, p: &Plan) -> String {
        let mut text = self.status.id().to_owned();
        if let (Some([lo, hi]), Some([a, b])) = (self.interval, self.indices) {
            text.push_str(&format!(
                " · {lo}…{hi} {} · samples {} and {}",
                p.rule.unit,
                a + 1,
                b + 1
            ));
        }
        text
    }
}
pub fn decide(p: &Plan, run: Option<&Run>) -> Decision {
    let empty = |status| Decision {
        status,
        interval: None,
        indices: None,
    };
    let Some(r) = run else {
        return empty(Status::Unrun);
    };
    if r.trace.is_empty() {
        return empty(Status::Unrun);
    }
    if r.plan.id != p.id || r.validate().is_err() || p.validate().is_err() {
        return empty(Status::Blocked);
    }
    let end = |sign: f64| {
        let value = |i: usize| r.trace[i].value + sign * r.trace[i].error;
        let mut at = 0;
        for i in 1..r.trace.len() {
            if match p.rule.measure {
                Measure::Peak => value(i) > value(at),
                Measure::Minimum => value(i) < value(at),
                Measure::Last => true,
            } {
                at = i
            }
        }
        (at, value(at))
    };
    let (a, lo) = end(-1.);
    let (b, hi) = end(1.);
    Decision {
        status: p.rule.limit.decide((lo, hi)),
        interval: Some([lo, hi]),
        indices: Some([a, b]),
    }
}

/// Plans and evidence are append-only even through the generic source API.
pub(crate) fn reserved(path: &str) -> bool {
    crate::study::measurement::trial::reserved(path) || [
        crate::study::portable::attempt::ROOT,
        PLANS,
        RUNS,
        component::CLAIMS,
        component::OBSERVED,
        component::supplier::ROOT,
        correction::PROPOSALS,
        correction::CHECKS,
        "evidence/reproduction/",
        crate::logic::OBSERVATIONS,
        crate::silicon::submission::ROOT,
        crate::ledger::maintenance::ROOT,
        crate::ledger::transfer::ROOT,
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
}
pub(crate) fn admit(s: &Session, path: &str, bytes: &[u8], role: Role) -> Result<(), crate::Error> {
    if path.starts_with(crate::study::portable::attempt::ROOT) {
        return crate::study::portable::attempt::admit(s,path,bytes,role).map_err(crate::Error::Refused);
    }
    if crate::study::measurement::trial::reserved(path) {
        return crate::study::measurement::trial::admit(s, path, bytes, role);
    }
    if !reserved(path) {
        return Ok(());
    }
    let refusal = |e: String| crate::Error::Refused(format!("{path} · {e}"));
    if s.bytes_of(path).is_some() {
        return Err(refusal(
            "Preserve this record and choose a new name.".into(),
        ));
    }
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(refusal("Acceptance record too large.".into()));
    }
    if path.starts_with(component::CLAIMS) || path.starts_with(component::OBSERVED) {
        return component::admit(s,path,bytes,role).map_err(refusal);
    }
    if path.starts_with(component::supplier::ROOT) {
        return component::supplier::admit(s,path,bytes,role).map_err(refusal);
    }
    if path.starts_with(crate::silicon::submission::ROOT) {
        use crate::silicon::submission::{Candidate, Qualification, REVIEW, QUALIFIED, ROOT};
        if role != Role::Evidence {
            return Err(refusal("Keep silicon decisions as operator evidence.".into()));
        }
        if path.starts_with(&format!("{ROOT}review/")) {
            let e: Entry<Candidate> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
            if e.schema != REVIEW || path != Candidate::path(&e.body.id) {
                return Err(refusal("Use the exact silicon candidate identity.".into()));
            }
            return e.body.validate(s).map_err(refusal);
        }
        let e: Entry<Qualification> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != QUALIFIED || path != Qualification::path(&e.body.id) {
            return Err(refusal("Use the recorded qualification identity.".into()));
        }
        return e.body.validate(s).map(|_| ()).map_err(refusal);
    }
    if path.starts_with(crate::logic::OBSERVATIONS) {
        use crate::logic::{Programming,RECORD};
        let e:Entry<Programming>=serde_json::from_slice(bytes).map_err(|e|refusal(e.to_string()))?;
        if e.schema!=RECORD || role!=Role::Evidence || path!=Programming::path(&e.body.id){
            return Err(refusal("Use the programming observation identity and evidence role.".into()))
        }
        return e.body.validate(s).map_err(refusal)
    }
    if path.starts_with(crate::ledger::transfer::ROOT) {
        use crate::ledger::transfer::{SCHEMA, Handoff};
        let e: Entry<Handoff> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != SCHEMA || role != Role::Evidence || path != Handoff::path(&e.body.id) {
            return Err(refusal("Use the handoff name and evidence role.".into()));
        }
        return e.body.admit(s).map_err(refusal);
    }
    if path.starts_with(crate::ledger::maintenance::ROOT) {
        use crate::ledger::maintenance::{SCHEMA, Visit};
        let e: Entry<Visit> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != SCHEMA || role != Role::Evidence || path != Visit::path(&e.body.id) {
            return Err(refusal("Use the service record name and evidence role.".into()));
        }
        return e.body.admit(s).map_err(refusal);
    }
    if path.starts_with("evidence/reproduction/") {
        let e: Entry<serde_json::Value> =
            serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != "ailuros.independent-repair/1"
            || role != Role::Evidence
            || !e.body.get("id").and_then(|v| v.as_str()).is_some_and(|id| {
                name(id).is_ok() && path == format!("evidence/reproduction/{id}.json")
            })
        {
            return Err(refusal(
                "Use an independent repair observation with this name.".into(),
            ));
        }
        return Ok(());
    }
    if path.starts_with(correction::PROPOSALS) || path.starts_with(correction::CHECKS) {
        return correction::admit(path, bytes, role).map_err(refusal);
    }
    if path.starts_with(PLANS) {
        let e: Entry<Plan> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != AGREED
            || role != Role::Source
            || Plan::path(&e.body.id) != path
            || e.body.build.project != s.project().0
        {
            return Err(refusal("Incorrect plan identity or role.".into()));
        }
        e.body.validate().map_err(refusal)?;
        e.body.build.current(s).map_err(refusal)?;
        sequence::ready(s, &e.body).map_err(refusal)?;
    } else {
        let e: Entry<Run> = serde_json::from_slice(bytes).map_err(|e| refusal(e.to_string()))?;
        if e.schema != MEASURED || role != Role::Evidence || Run::path(&e.body.id) != path {
            return Err(refusal("Incorrect evidence identity or role.".into()));
        }
        e.body.validate().map_err(refusal)?;
        let (p, k) = plan(s, &e.body.plan.id).map_err(refusal)?;
        if k != e.body.plan {
            return Err(refusal("This interval refers to a different plan.".into()));
        }
        p.build.current(s).map_err(refusal)?;
        sequence::ready(s, &p).map_err(refusal)?;
        if correction::same_limit(s, &p).map_err(refusal)? {
            correction::required(s, &p).map_err(refusal)?;
        }
    }
    Ok(())
}

/// A handoff is recomputed on demand. Neither the plan nor a physical
/// observation contains a writable pass flag.
#[derive(Default)]
pub struct Review {
    pub claims: BTreeMap<Mode, Vec<String>>,
    pub open: Vec<String>,
    pub inputs: BTreeSet<String>,
}
impl Review {
    pub fn text(&self) -> String {
        let mut lines = vec![if self.open.is_empty() {
            "Acceptance criteria met".into()
        } else {
            "Acceptance remains open".into()
        }];
        for mode in Mode::ALL {
            if let Some(claims) = self.claims.get(&mode) {
                lines.extend(claims.iter().map(|s| format!("{} · {s}", mode.label())))
            }
        }
        lines.extend(self.open.iter().cloned());
        lines.join("\n")
    }
}
pub fn independence(s: &Session, review: &mut Review) {
    review.open.extend(crate::logic::open_choices(s));
    for (path,file) in s.sources().iter().filter(|(p,_)|p.starts_with(crate::logic::CHOICES)) {
        review.inputs.insert(path.clone());
        if let Ok(choice) = serde_json::from_slice::<crate::logic::Choice>(&file.bytes) {
            review.inputs.extend(choice.digests.into_keys());
        }
    }
    let r = s.verified_review();
    let revision = crate::session::revision_of(s.project(), s.entry(), s.sources());
    if r.items().is_empty() {
        review
            .open
            .push("Review the project's dependency inventory.".into())
    }
    if let Err(blocks) = r.releasable(&revision) {
        review
            .open
            .extend(blocks.iter().map(|b| format!("Independence · {b}")))
    }
    for path in [
        "requirements/decisions.json",
        "requirements/dependencies.json",
    ] {
        if s.bytes_of(path).is_some() {
            review.inputs.insert(path.to_owned());
        }
    }
}
/// Review every active criterion, including those still awaiting a trial.
/// A successor replaces the comparison only. The earlier evidence remains
/// visible under its original ID even if the new comparison is unrun.
pub fn review(s: &Session) -> Result<Review, String> {
    let mut out = Review::default();
    independence(s, &mut out);
    let mut active = BTreeMap::new();
    let mut earlier = BTreeSet::new();
    let mut runs = BTreeMap::<String, Vec<Run>>::new();
    for id in ids(s, PLANS) {
        let (p, _) = plan(s, id)?;
        if let Some(prev) = &p.predecessor {
            let (old, link) = plan(s, &prev.id)?;
            if link != *prev
                || old.rule.quantity != p.rule.quantity
                || old.rule.unit != p.rule.unit
                || old.mode != p.mode
            {
                return Err(format!(
                    "{id} cannot supersede {}. Review the comparison.",
                    prev.id
                ));
            }
            earlier.insert(prev.id.clone());
        }
        active.insert(id, p);
        out.inputs.insert(Plan::path(id));
    }
    for id in ids(s, RUNS) {
        let (r, p) = observation(s, id)?;
        runs.entry(p.id).or_default().push(r);
        out.inputs.insert(Run::path(id));
    }
    for (id, p) in active {
        if earlier.contains(id) {
            continue;
        }
        if let Err(e) = correction::required(s, &p) {
            out.open.push(format!("{id} · {e}"))
        }
        if let Err(e) = sequence::matched(s, &p) {
            out.open.push(format!("{id} · {e}"))
        }
        let claims = out.claims.entry(p.mode).or_default();
        let trials = runs.remove(id).unwrap_or_default();
        if trials.is_empty() {
            claims.push(format!("{id} · unrun"));
            out.open.push(format!("Missing trial for {id}"));
            continue;
        }
        // An unsuccessful observation cannot be hidden by choosing a
        // more favourable repetition under the same frozen conditions.
        for r in trials {
            let d = decide(&p, Some(&r));
            let line = format!("{id} / {} · {} · {}", r.id, p.rule.quantity, d.summary(&p));
            if d.status != Status::Passed {
                out.open.push(line.clone())
            }
            claims.push(line);
        }
    }
    for mode in Mode::ALL {
        if !out.claims.contains_key(&mode) {
            out.open
                .push(format!("{} · no criterion or trial", mode.label()))
        }
    }
    Ok(out)
}

/// A retrospective comparison never qualifies a new trial.
pub fn reconsider(s: &Session, id: &str, run: &str) -> Result<String, String> {
    let (current, _) = plan(s, id)?;
    let (r, prior) = observation(s, run)?;
    let (_, previous_key) = plan(s, &prior.id)?;
    if current.predecessor.as_ref() != Some(&previous_key)
        || current.mode != prior.mode
        || current.rule.unit != prior.rule.unit
        || current.rule.quantity != prior.rule.quantity
        || current.rule.measure != prior.rule.measure
    {
        return Err(
            "Choose the directly preceding trial with the same quantity, statistic and units."
                .into(),
        );
    }
    let original = decide(&prior, Some(&r));
    let [lo, hi] = original
        .interval
        .ok_or("There is no prior interval to compare.")?;
    Ok(format!(
        "Original {} at {} · {} · {}\nRetrospective comparison {} at {} · {} · {}. A new measured run remains required.",
        prior.id,
        prior.build.revision,
        prior.rule.limit.text(&prior.rule.unit),
        original.summary(&prior),
        id,
        current.build.revision,
        current.rule.limit.text(&current.rule.unit),
        current.rule.limit.decide((lo, hi)).id()
    ))
}
