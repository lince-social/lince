//! The project owns the script, the complete input set, the output
//! contract and its interpretation. The interface supplies a confined
//! runner for the chosen reviewed adapter, with a local executable pin.
mod script;
pub mod timing;
use super::{
    clock::Clock,
    gates::{Library, Plan},
    process::{Process, View},
    technology::Conditions,
    *,
};
use crate::session::sha256_hex;
pub type Payloads = BTreeMap<String, Vec<u8>>;
pub type StagedInputs = Vec<(&'static str, Vec<u8>)>;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Route,
    Timing(String),
}
impl Step {
    pub fn adapter(&self) -> &'static str {
        match self {
            Self::Route => "openroad.flow",
            Self::Timing(_) => "opensta.timing",
        }
    }
    pub fn report(&self, id: &str) -> Result<String, String> {
        let file = match self {
            Self::Route => "routing.json".to_owned(),
            Self::Timing(name) => {
                campaign::name(name)?;
                format!("timing-{name}.json")
            }
        };
        product(id, "verification", &file)
    }
    fn files(&self, id: &str) -> Result<BTreeMap<&'static str, String>, String> {
        Ok(match self {
            Step::Route => BTreeMap::from([
                ("route.def", product(id, "layout", "route.def")?),
                ("layout.v", product(id, "layout", "layout.v")?),
                (
                    "parasitics.spef",
                    product(id, "extraction", "parasitics.spef")?,
                ),
                ("flow.rpt", product(id, "verification", "flow.rpt")?),
            ]),
            Step::Timing(name) => BTreeMap::from([(
                "timing.rpt",
                product(id, "verification", &format!("timing-{name}.rpt"))?,
            )]),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Routed { violations: u32 },
    Timed(timing::Margins),
}
impl Outcome {
    pub fn passed(&self) -> bool {
        match self {
            Self::Routed { violations } => *violations == 0,
            Self::Timed(m) => m.passed(),
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Self::Routed { violations } => format!(
                "Routed · {violations} router violations · independent geometry and connectivity checks pending"
            ),
            Self::Timed(m) => m.describe(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub study: String,
    pub step: Step,
    pub choice: Selection,
    pub operating: Conditions,
    pub clock: Clock,
    pub inputs: Versions,
    pub invocation: Versions,
    pub producer: String,
    pub program_sha256: String,
    pub products: Versions,
    pub outcome: Outcome,
}
impl Record {
    pub fn read(s: &Session, id: &str, step: &Step) -> Result<Self, String> {
        let path = step.report(id)?;
        let src = s
            .sources()
            .get(&path)
            .ok_or_else(|| format!("No {path}."))?;
        let r: Self = decode(&src.bytes)?;
        if r.step != *step
            || r.study != id
            || !r.producer.starts_with(&format!("{} · ", step.adapter()))
            || r.program_sha256.len() != 64
            || !r.program_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || src.inputs != r.inputs.0.keys().cloned().collect::<Vec<_>>()
            || src.role != Role::Derived
            || src.producer.as_ref() != Some(&r.producer)
            || step.files(id)?.into_values().collect::<BTreeSet<_>>()
                != r.products.0.keys().cloned().collect::<BTreeSet<_>>()
        {
            return Err(format!("Review the job identity and producer at {path}."));
        }
        r.products.intact(s)?;
        for p in r.products.0.keys() {
            let m = &s.sources()[p];
            if m.inputs != src.inputs || m.producer != src.producer || m.role != Role::Derived {
                return Err(format!("The producer or inputs of {p} changed."));
            }
        }
        Ok(r)
    }
    /// Read an output of this job. An editable source at the same path, a
    /// stale product or bytes from another invocation cannot stand in for it.
    pub fn product_text<'a>(
        &self,
        s: &'a Session,
        stage: &str,
        file: &str,
    ) -> Result<&'a str, String> {
        let path = product(&self.study, stage, file)?;
        self.inputs.intact(s)?;
        let item = s.require_current(&path)?;
        if self.products.0.get(&path) != Some(&item.digest)
            || item.role != Role::Derived
            || item.producer.as_ref() != Some(&self.producer)
            || item.inputs.iter().ne(self.inputs.0.keys())
        {
            return Err(format!("Use the reviewed job's own derived product for {path}."));
        }
        std::str::from_utf8(&item.bytes).map_err(|_| format!("Use UTF-8 text for {path}."))
    }

    pub fn carry(&self, s: &Session, dst: &mut Versions) -> Result<(), String> {
        self.inputs.current(s)?;
        self.products.current(s)?;
        for p in self.inputs.0.keys().chain(self.products.0.keys()) {
            dst.add(s, p)?
        }
        let report = self.step.report(&self.study)?;
        s.require_current(&report)?;
        dst.add(s, &report)
    }
}
pub struct Request {
    study: String,
    step: Step,
    choice: Selection,
    operating: Conditions,
    inputs: Versions,
    plan: Plan,
    arguments: StagedInputs,
}
pub struct ResultSet {
    pub record: Record,
    pub files: Payloads,
}
fn member(s: &Session, p: &str) -> Result<Vec<u8>, String> {
    s.bytes_of(p)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("Missing {p}."))
}
impl Request {
    pub fn prepare(
        s: &Session,
        study: &str,
        c: &Selection,
        plan: &Plan,
        mut inputs: Versions,
        step: Step,
    ) -> Result<Self, String> {
        campaign::name(study)?;
        inputs.current(s)?;
        let process = Process::read(s, &c.process)?;
        let frozen = process.freeze(s, c, false)?;
        for p in frozen.0.keys() {
            inputs.add(s, p)?
        }
        inputs.add(s, &c.constraints)?;
        let clk = Clock::parse(text(s, &c.constraints)?)?;
        let tech = library::Technology::read(s, &process, c)?;
        tech.match_lef(
            text(s, &process.asset(c, View::Technology)?.member)?,
            text(s, &process.asset(c, View::Cells)?.member)?,
        )?;
        let kit = tech.kit;
        let get = |role| member(s, &process.asset(c, role)?.member);
        if Library::read(&get(View::Logic)?)? != plan.library || clk != plan.clock {
            return Err("Remap the current cells and clock constraints.".into());
        }
        let mapped = product(study, "layout", "mapped.v")?;
        inputs.add(s, &mapped)?;
        let netlist = member(s, &mapped)?;
        if s.sources()[&mapped].role != Role::Derived || netlist != plan.netlist()?.as_bytes() {
            return Err("The mapped Verilog and gate network disagree.".into());
        }
        let corner = match &step {
            Step::Route => &c.corners[0],
            Step::Timing(k) if c.corners.contains(k) => k,
            _ => return Err("Select one of the study corners.".into()),
        };
        let operating = Conditions::read(s, &process, c, &kit, corner)?;
        let point = &process.corners[corner];
        let liberty = text(s, &process.assets[&point.liberty].member)?;
        let mut arguments = vec![
            ("constraints", clk.for_library(liberty)?.into_bytes()),
            (
                "liberty",
                member(s, &process.assets[&point.liberty].member)?,
            ),
            (
                "corners",
                member(s, &process.assets[&point.conditions].member)?,
            ),
        ];
        match &step {
            Step::Route => arguments.extend([
                ("netlist", netlist),
                ("tech_lef", get(View::Technology)?),
                ("cell_lef", get(View::Cells)?),
                ("rules", get(View::Extraction)?),
                (
                    "script",
                    script::layout(&kit, c, &plan.library.site)?.into_bytes(),
                ),
            ]),
            Step::Timing(name) => {
                let route =
                    Self::prepare(s, study, c, plan, inputs.clone(), Step::Route)?.review(s)?;
                route.carry(s, &mut inputs)?;
                let netlist = verification::connectivity::timing_netlist(
                    route.product_text(s, "layout", "layout.v")?, &kit,
                )?;
                arguments.extend([
                    ("netlist", netlist.into_owned().into_bytes()),
                    (
                        "spef",
                        route.product_text(s, "extraction", "parasitics.spef")?.as_bytes().to_vec(),
                    ),
                    ("script", script::timing(name)?.into_bytes()),
                ]);
            }
        }
        Ok(Self {
            study: study.into(),
            choice: c.clone(),
            operating,
            step,
            inputs,
            plan: plan.clone(),
            arguments,
        })
    }
    pub fn adapter(&self) -> &'static str {
        self.step.adapter()
    }
    fn invocation(&self) -> Versions {
        Versions(
            self.arguments
                .iter()
                .map(|(k, data)| ((*k).into(), sha256_hex(data)))
                .collect(),
        )
    }
    fn analyze(&self, files: &Payloads) -> Result<Outcome, String> {
        let bytes = |stage, name: &str| -> Result<&str, String> {
            let p = product(&self.study, stage, name)?;
            std::str::from_utf8(files.get(&p).ok_or_else(|| format!("Missing {p}."))?)
                .map_err(|e| e.to_string())
        };
        match &self.step {
            Step::Route => {
                let mut rows = bytes("verification", "flow.rpt")?.lines();
                if rows.next() != Some("lince_top routed") {
                    return Err("The router did not finish this block.".into());
                }
                let violations = rows
                    .next()
                    .and_then(|r| r.strip_prefix("violations "))
                    .and_then(|s| s.parse::<u32>().ok())
                    .ok_or("No router violation count.")?;
                let def = bytes("layout", "route.def")?;
                let spef = bytes("extraction", "parasitics.spef")?;
                let v = bytes("layout", "layout.v")?;
                if !def.contains("DESIGN lince_top ")
                    || !def.contains("END NETS")
                    || !def.contains("END COMPONENTS")
                    || !def.contains("END DESIGN")
                    || !def.contains("ROUTED")
                    || !v.contains("module lince_top")
                    || !v.contains("endmodule")
                    || !spef.lines().any(|l| {
                        l.starts_with("*DESIGN ")
                            && l.split_whitespace().nth(1) == Some("\"lince_top\"")
                    })
                    || !spef.contains("*D_NET")
                    || !spef.contains("*RES")
                    || !spef.contains("*CAP")
                {
                    return Err("Read back a complete DEF, extracted SPEF and routed Verilog for lince_top.".into());
                }
                Ok(Outcome::Routed { violations })
            }
            Step::Timing(name) => Ok(Outcome::Timed(timing::Margins::read(
                bytes("verification", &format!("timing-{name}.rpt"))?,
                name,
                &self.plan,
            )?)),
        }
    }
    /// Recompute the interpretation using today's parser and the saved raw
    /// reports. The installed programs are not needed for inspection.
    pub fn review(&self, s: &Session) -> Result<Record, String> {
        let r = Record::read(s, &self.study, &self.step)?;
        r.inputs.current(s)?;
        r.products.current(s)?;
        s.require_current(&self.step.report(&self.study)?)?;
        let files = r
            .products
            .0
            .keys()
            .map(|p| Ok((p.clone(), member(s, p)?)))
            .collect::<Result<Payloads, String>>()?;
        if r.invocation != self.invocation()
            || r.inputs != self.inputs
            || r.choice != self.choice
            || r.operating != self.operating
            || r.clock != self.plan.clock
            || r.outcome != self.analyze(&files)?
        {
            return Err("Regenerate with the current project, adapter and process views.".into());
        }
        Ok(r)
    }
    pub fn execute(
        mut self,
        producer: String,
        program_sha256: String,
        run: impl FnOnce(StagedInputs) -> Result<Payloads, String>,
    ) -> Result<ResultSet, String> {
        if !producer.starts_with(&format!("{} · ", self.adapter()))
            || program_sha256.len() != 64
            || !program_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Use a reviewed provider and executable digest.".into());
        }
        self.plan.equivalence()?;
        let invocation = self.invocation();
        let mut outputs = run(std::mem::take(&mut self.arguments))?;
        let mut files = Payloads::new();
        for (name, path) in self.step.files(&self.study)? {
            let data = outputs
                .remove(name)
                .filter(|b| !b.is_empty())
                .ok_or_else(|| format!("Missing worker output {name}."))?;
            files.insert(path, data);
        }
        if !outputs.is_empty() {
            return Err("Unexpected physical outputs.".into());
        }
        let outcome = self.analyze(&files)?;
        let record = Record {
            study: self.study,
            step: self.step,
            choice: self.choice,
            clock: self.plan.clock,
            operating: self.operating,
            inputs: self.inputs,
            producer,
            program_sha256,
            invocation,
            products: Versions(
                files
                    .iter()
                    .map(|(p, b)| (p.clone(), sha256_hex(b)))
                    .collect(),
            ),
            outcome,
        };
        Ok(ResultSet { record, files })
    }
}
