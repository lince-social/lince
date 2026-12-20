//! A local package study, a recorded review and an independently issued
//! qualification are separate records. Only the last can admit a release
//! member. A recorded external decision is evidence supplied by the
//! operator, not authentication of a third party or an order to fabricate.
use super::{
    jobs::{Record, Step},
    package::Assessment,
    process::{Process, View},
    stream::{Format, Readback},
    *,
};
use crate::{dependencies::Tri, logic::INVENTORY, session::sha256_hex};
use lince_ailuros_package::Inventory;
pub const ROOT: &str = "evidence/silicon/";
pub const REVIEW: &str = "ailuros.silicon-candidate/1";
pub const QUALIFIED: &str = "ailuros.silicon-qualification/1";
pub const KIND: &str = "package-study";
pub const PRODUCER: &str = "silicon-package/1";
pub const RELEASE_TOOL: &str = "silicon-submission/1";
pub const CHECKS: [&str; 7] = [
    "readback",
    "geometry",
    "connectivity",
    "equivalence",
    "timing",
    "power-thermal",
    "fabrication",
];

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fabrication {
    pub foundry: String,
    pub agreement: String,
    pub formats: BTreeSet<Format>,
    pub independent_manufacture: bool,
}
impl Fabrication {
    pub fn read(s: &Session, c: &Selection) -> Result<Self, String> {
        let p = Process::read(s, &c.process)?;
        let path = &p.asset(c, View::Fabrication)?.member;
        let f: Self = decode(text(s, path)?.as_bytes())?;
        campaign::label("fabrication service", &f.foundry)?;
        campaign::label("fabrication agreement revision", &f.agreement)?;
        if f.formats.is_empty() {
            return Err("Specify the stream formats the foundry has qualified.".into());
        }
        Ok(f)
    }
}
pub fn revision(v: &Versions) -> Result<String, String> {
    Ok(sha256_hex(
        &serde_json::to_vec(v).map_err(|e| e.to_string())?,
    ))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub physical: String,
    pub verification: String,
    pub bonds: String,
    pub choice: Selection,
    pub revision: String,
    pub exchange: String,
    pub layout: Readback,
    pub exercises: BTreeSet<String>,
    pub fabrication: Fabrication,
    pub installed: Assessment,
}
impl Study {
    pub fn path(id: &str) -> String {
        format!("experiments/{KIND}.{id}.field.json")
    }
    pub fn artwork(id: &str, physical: &str, format: Format) -> Result<String, String> {
        campaign::name(id)?;
        product(
            physical,
            "exchange",
            &format!("{id}.{}", format.extension()),
        )
    }
    pub fn summary(&self) -> String {
        let l = &self.layout;
        format!(
            "Package study · {} · {}\n{} for {} · {:?} · top {} · {} DBU/µm · {} cells · {} references · {} rectangles · layers {:?}\n{} · SHA-256 {}\nExercise masters {:?}\n{}",
            self.physical,
            self.revision,
            self.fabrication.foundry,
            self.installed.system.bonds.recipient,
            l.format,
            l.top,
            l.dbu_per_um,
            l.cells,
            l.references,
            l.rectangles,
            l.layers,
            self.exchange,
            l.sha256,
            self.exercises,
            self.installed.summary()
        )
    }
}

#[derive(Deserialize)]
struct Field<T> {
    schema: String,
    key: Identity,
    producer: String,
    inputs: Versions,
    data: T,
}
#[derive(Deserialize)]
struct Identity {
    kind: String,
    id: String,
}
fn field<T: serde::de::DeserializeOwned>(
    s: &Session,
    kind: &str,
    id: &str,
    producer: &str,
) -> Result<Field<T>, String> {
    campaign::name(id)?;
    let p = format!("experiments/{kind}.{id}.field.json");
    let m = s
        .sources()
        .get(&p)
        .ok_or_else(|| format!("Generate {p}."))?;
    let f: Field<T> = decode(&m.bytes)?;
    if m.role != Role::Derived
        || f.schema != "ailuros.field/1"
        || f.key.kind != kind
        || f.key.id != id
        || f.producer != producer
        || m.producer.as_deref() != Some(producer)
        || m.inputs.iter().ne(f.inputs.0.keys())
        || !f
            .inputs
            .0
            .contains_key(&format!("experiments/{kind}.{id}.study.json"))
    {
        return Err(format!("Review {p} and its producer."));
    }
    f.inputs.current(s)?;
    s.require_current(&p)?;
    Ok(f)
}
fn read_study(s: &Session, id: &str) -> Result<(Study, Versions), String> {
    let f = field::<Study>(s, KIND, id, PRODUCER)?;
    let d = f.data;
    let mut inputs = f.inputs;
    let fab = Fabrication::read(s, &d.choice)?;
    let c = &d.installed.system;
    let format = Format::select(&c.bonds.accepted, &fab.formats)?;
    let review =
        field::<verification::Report>(s, "silicon-review", &d.verification, "silicon-review/1")?;
    let bond_path = package::Bonds::path(&d.bonds)?;
    if revision(&inputs)? != d.revision
        || d.fabrication != fab
        || d.layout.format != format
        || d.exchange != Study::artwork(id, &d.physical, format)?
        || !inputs.0.contains_key(&bond_path)
        || decode::<package::Bonds>(text(s, &bond_path)?.as_bytes())? != c.bonds
        || !inputs.0.contains_key(&format!(
            "experiments/silicon-review.{}.field.json",
            d.verification
        ))
        || !review.data.passed()
        || review.data.study != d.physical
        || review.data.choice != d.choice
        || d.installed
            .corners
            .iter()
            .map(|x| &x.name)
            .ne(d.choice.corners.iter())
        || !d.installed.problems.is_empty()
        || !d.exercises.is_empty()
        || !review.data.survey.exercise_masters.is_empty()
    {
        return Err("Resolve all package and silicon findings, use authorized non-exercise cells and review this exact revision.".into());
    }
    let p = Process::read(s, &d.choice.process)?;
    let mut expected = p.freeze(s, &d.choice, false)?;
    for step in
        std::iter::once(Step::Route).chain(d.choice.corners.iter().cloned().map(Step::Timing))
    {
        let r = Record::read(s, &d.physical, &step)?;
        if r.choice != d.choice || !r.outcome.passed() {
            return Err(format!("Review {} for this process.", step.adapter()));
        }
        r.carry(s, &mut expected)?
    }
    for p in expected.0.keys().chain(review.inputs.0.keys()) {
        if !inputs.0.contains_key(p) {
            return Err(format!("Restore the missing input {p}."));
        }
    }
    let art = s.require_current(&d.exchange)?;
    if art.role != Role::Derived
        || art.producer.as_deref() != Some(PRODUCER)
        || art.inputs.iter().ne(inputs.0.keys())
        || art.digest != d.layout.sha256
        || art.digest != sha256_hex(&art.bytes)
        || d.layout.top != "lince_top"
        || d.layout.dbu_per_um != 1000
        || d.layout.layers.is_empty()
    {
        return Err("Repeat the layout readback.".into());
    }
    inputs.add(s, &Study::path(id))?;
    inputs.add(s, &d.exchange)?;
    Ok((d, inputs))
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub study: String,
    pub reviewer: String,
    pub recorded: String,
    pub decision: String,
    pub revision: String,
    pub artwork: String,
    pub inputs: Versions,
}
impl Candidate {
    pub fn path(id: &str) -> String {
        format!("{ROOT}review/{id}.json")
    }
    pub fn new(
        s: &Session,
        id: &str,
        study: &str,
        reviewer: &str,
        recorded: &str,
        decision: &str,
    ) -> Result<Self, String> {
        campaign::name(id)?;
        campaign::label("reviewer", reviewer)?;
        campaign::label("review date", recorded)?;
        campaign::label("review decision and basis", decision)?;
        let (d, inputs) = read_study(s, study)?;
        Ok(Self {
            id: id.into(),
            study: study.into(),
            reviewer: reviewer.into(),
            recorded: recorded.into(),
            decision: decision.into(),
            revision: d.revision,
            artwork: d.layout.sha256,
            inputs,
        })
    }
    pub(crate) fn validate(&self, s: &Session) -> Result<(), String> {
        if *self
            != Self::new(
                s,
                &self.id,
                &self.study,
                &self.reviewer,
                &self.recorded,
                &self.decision,
            )?
        {
            return Err("The reviewed revision changed.".into());
        }
        Ok(())
    }
    pub fn keep(&self, s: &mut Session) -> Result<(), String> {
        campaign::keep(s, &Self::path(&self.id), REVIEW, Role::Evidence, self)
    }
    pub fn read(s: &Session, id: &str) -> Result<(Self, String), String> {
        campaign::name(id)?;
        let (c, hash) = campaign::read::<Self>(s, &Self::path(id), REVIEW, Role::Evidence)?;
        if c.id != id {
            return Err("Use the recorded candidate name.".into());
        }
        c.validate(s)?;
        Ok((c, hash))
    }
}

/// No check is pre-accepted. Keep the independent report with its provider
/// fingerprint. Nothing in the record is a request to run that provider.
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub provider: String,
    pub tool_sha256: String,
    pub method: String,
    pub report: String,
    pub report_sha256: String,
    pub passed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Qualification {
    pub id: String,
    pub candidate: String,
    pub candidate_sha256: String,
    pub revision: String,
    pub artwork: String,
    pub foundry: String,
    pub agreement: String,
    pub recipient: String,
    pub organization: String,
    pub examiner: String,
    pub recorded: String,
    pub independent: bool,
    pub may_distribute_reports: bool,
    pub findings: BTreeMap<String, Finding>,
}
fn independent_tool(
    s: &Session,
    inv: &Inventory,
    study: &str,
    operation: &str,
    hash: &str,
) -> Result<(), String> {
    let key = format!("silicon.{study}.{operation}");
    let review = s.verified_review();
    let mut ok = false;
    for item in inv.items.iter().filter(|i| i.affects.contains(&key)) {
        let d = review
            .decision(&item.id)
            .ok_or_else(|| format!("Review {} for {key}.", item.id))?;
        if !d.accepted
            || item.is_unresolved()
            || review.status(&item.id).available != Tri::Yes
            || review.recorded_at(&item.id)
                != Some(item.sha256.as_deref().unwrap_or(&item.revision))
            || d.obligations.iter().any(|d| d.kind.blocks())
        {
            return Err(format!(
                "{key} requires an independent, obtainable provider. Review {}.",
                item.id
            ));
        }
        ok |= item.sha256.as_deref() == Some(hash)
    }
    if !ok {
        return Err(format!(
            "Record the verified provider of {key} at SHA-256 {hash}."
        ));
    }
    Ok(())
}
impl Qualification {
    pub fn draft(id: &str) -> Result<String, String> {
        campaign::name(id)?;
        Ok(format!("logic/{id}.qualification.json"))
    }
    pub fn path(id: &str) -> String {
        format!("{ROOT}qualified/{id}.json")
    }
    pub fn template(s: &Session, id: &str, review: &str) -> Result<Self, String> {
        campaign::name(id)?;
        let (c, hash) = Candidate::read(s, review)?;
        let (d, _) = read_study(s, &c.study)?;
        Ok(Self {
            id: id.into(),
            candidate: c.id,
            candidate_sha256: hash,
            revision: c.revision,
            artwork: c.artwork,
            foundry: d.fabrication.foundry,
            agreement: d.fabrication.agreement,
            recipient: d.installed.system.bonds.recipient,
            organization: String::new(),
            examiner: String::new(),
            recorded: String::new(),
            independent: false,
            may_distribute_reports: false,
            findings: CHECKS
                .into_iter()
                .map(|name| (name.to_string(), Finding::default()))
                .collect(),
        })
    }
    pub(crate) fn validate(&self, s: &Session) -> Result<(Study, Versions), String> {
        campaign::name(&self.id)?;
        let (c, hash) = Candidate::read(s, &self.candidate)?;
        let (d, mut inputs) = read_study(s, &c.study)?;
        for (key, v) in [
            ("examiner", &self.examiner),
            ("independent organization", &self.organization),
            ("qualification date", &self.recorded),
        ] {
            campaign::label(key, v)?
        }
        if !self.independent
            || !self.may_distribute_reports
            || self.examiner.to_lowercase() == c.reviewer.to_lowercase()
            || self.candidate_sha256 != hash
            || self.revision != c.revision
            || self.artwork != c.artwork
            || self.foundry != d.fabrication.foundry
            || self.agreement != d.fabrication.agreement
            || !d.fabrication.independent_manufacture
            || self.recipient != d.installed.system.bonds.recipient
            || self.findings.len() != CHECKS.len()
        {
            return Err("Require an independent examiner, exact candidate, permitted reports and non-exclusive fabrication terms.".into());
        }
        let process = Process::read(s, &d.choice.process)?;
        process.independent(s, &d.choice)?;
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).ok_or("No dependency inventory.")?)
            .map_err(|e| e.to_string())?;
        let mut base_tools = BTreeSet::new();
        for step in
            std::iter::once(Step::Route).chain(d.choice.corners.iter().cloned().map(Step::Timing))
        {
            let r = Record::read(s, &d.physical, &step)?;
            let operation = if matches!(step, Step::Route) {
                "openroad"
            } else {
                "opensta"
            };
            independent_tool(s, &inv, &d.physical, operation, &r.program_sha256)?;
            base_tools.insert(r.program_sha256);
        }
        let mut reports = BTreeSet::new();
        for name in CHECKS {
            let f = self
                .findings
                .get(name)
                .ok_or_else(|| format!("Missing independent {name} report."))?;
            campaign::label("provider and version", &f.provider)?;
            campaign::label("independent method", &f.method)?;
            if !f.passed
                || f.report.trim().is_empty()
                || f.report.len() > 256 * 1024
                || f.report.contains('\0')
                || f.report_sha256 != sha256_hex(f.report.as_bytes())
                || !reports.insert(&f.report_sha256)
                || f.tool_sha256.len() != 64
                || !f.tool_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(format!(
                    "Supply one distinct passing {name} report for this revision and its exact SHA-256."
                ));
            }
            if name == "readback"
                && (base_tools.contains(&f.tool_sha256) || !f.report.contains(&self.artwork))
            {
                return Err("Use a separate layout reader and identify the artwork hash in the readback report.".into());
            }
            independent_tool(s, &inv, &d.physical, name, &f.tool_sha256)?;
        }
        inputs.add(s, &Candidate::path(&c.id))?;
        Ok((d, inputs))
    }
    pub fn keep(s: &mut Session, id: &str) -> Result<(), String> {
        let q: Self = decode(text(s, &Self::draft(id)?)?.as_bytes())?;
        if q.id != id {
            return Err("Use the qualification name recorded by the examiner.".into());
        }
        campaign::keep(s, &Self::path(id), QUALIFIED, Role::Evidence, &q)
    }
    pub fn read(s: &Session, id: &str) -> Result<Self, String> {
        campaign::name(id)?;
        let (q, _) = campaign::read::<Self>(s, &Self::path(id), QUALIFIED, Role::Evidence)?;
        if q.id != id {
            return Err("Review the examiner's submission identity.".into());
        }
        Ok(q)
    }
    pub fn describe(&self, s: &Session) -> String {
        let state = self.validate(s).map_or_else(
            |why| format!("Historical or unavailable · {why}"),
            |_| "Independent qualification recorded".into(),
        );
        let mut lines = vec![format!(
            "{state} · {} · {} · {} · {}\n{} · {} · {}\n{} · {}",
            self.organization,
            self.examiner,
            self.recorded,
            self.recipient,
            self.foundry,
            self.agreement,
            self.revision,
            self.candidate,
            self.artwork
        )];
        for (name, f) in &self.findings {
            lines.push(format!(
                "{name} · {} · {} · {} · {}\n{}",
                f.provider, f.tool_sha256, f.method, f.report_sha256, f.report
            ))
        }
        lines.join("\n")
    }
}

struct Submission {
    target: String,
    source: String,
    digest: String,
    inputs: Vec<String>,
}
impl Submission {
    fn of(s: &Session, id: &str) -> Result<Self, String> {
        let q = Qualification::read(s, id)?;
        let (d, mut v) = q.validate(s)?;
        v.add(s, &Qualification::path(id))?;
        let target = format!(
            "{}{id}/lince_top.{}",
            sharing::RELEASE,
            d.layout.format.extension()
        );
        if v.0.keys().any(|p| p.starts_with(sharing::RELEASE)) {
            return Err("Use the physical study inputs before submission.".into());
        }
        Ok(Self {
            target,
            source: d.exchange,
            digest: q.artwork,
            inputs: v.0.into_keys().collect(),
        })
    }
}
pub fn stage(s: &mut Session, id: &str) -> Result<String, String> {
    let m = Submission::of(s, id)?;
    if s.bytes_of(&m.target).is_some() {
        return Err("This qualification already has a submission.".into());
    }
    let bytes = s.bytes_of(&m.source).ok_or("No reviewed stream.")?.to_vec();
    s.stage_derived(&m.target, bytes, m.inputs, RELEASE_TOOL.into())
        .map_err(|e| e.to_string())?;
    Ok(m.target)
}
pub(crate) fn authorize(
    s: &Session,
    path: &str,
    digest: &str,
    inputs: &[String],
) -> Result<(), String> {
    let id = path
        .strip_prefix(sharing::RELEASE)
        .and_then(|s| s.split_once('/'))
        .map(|(k, _)| k)
        .ok_or("Use the qualification ID for the submission.")?;
    let m = Submission::of(s, id)?;
    if path != m.target || digest != m.digest || inputs != m.inputs {
        return Err("Only the independently reviewed stream with its complete inputs may enter this submission.".into());
    }
    Ok(())
}
