use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_incremental::ContentHasher;
use lince_incremental::products::{Heads, Placed, ProductKey};

use crate::objects::ObjectRef;
use crate::{Error, ProjectId};

pub use crate::session::Capability;

const READ_DOMAIN: &str = "lince-ailuros-project 2026-12-16 job read set";
const REPLY_DOMAIN: &str = "lince-ailuros-project 2026-12-16 job reply";

#[derive(Clone, Debug, PartialEq)]
pub struct JobSpec {
    pub kind: JobKind,
    pub read: BTreeMap<String, String>,
    pub settings: serde_json::Value,
    pub expect: Vec<&'static str>,
    pub limits: Budget,
}

impl JobSpec {
    pub fn new(
        kind: JobKind,
        read: BTreeMap<String, String>,
        settings: serde_json::Value,
    ) -> JobSpec {
        JobSpec {
            kind,
            read,
            settings,
            expect: kind.outputs().to_vec(),
            limits: Budget::for_kind(kind),
        }
    }

    pub fn read_digest(&self) -> String {
        read_digest(&self.read)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobKind {
    NativeDc,
    NativeTransient,
    NativeBench,
    KicadErc,
    KicadNetlist,
    Ngspice,
    CargoBuild,
    IcarusSimulate,
    Synthesize,
    Mesh,
    SteadyHeat,
    TransientHeat,
    Elasticity,
    Motion,
    FabricationExport,
    FabricationReadback,
    Fmi,
}

pub const KINDS: [JobKind; 17] = [
    JobKind::NativeDc,
    JobKind::NativeTransient,
    JobKind::NativeBench,
    JobKind::KicadErc,
    JobKind::KicadNetlist,
    JobKind::Ngspice,
    JobKind::CargoBuild,
    JobKind::IcarusSimulate,
    JobKind::Synthesize,
    JobKind::Mesh,
    JobKind::SteadyHeat,
    JobKind::TransientHeat,
    JobKind::Elasticity,
    JobKind::Motion,
    JobKind::FabricationExport,
    JobKind::FabricationReadback,
    JobKind::Fmi,
];

impl JobKind {
    pub fn id(self) -> &'static str {
        match self {
            JobKind::NativeDc => "job.native-dc",
            JobKind::NativeTransient => "job.native-transient",
            JobKind::NativeBench => "job.native-bench",
            JobKind::KicadErc => "job.kicad-erc",
            JobKind::KicadNetlist => "job.kicad-netlist",
            JobKind::Ngspice => "job.ngspice",
            JobKind::CargoBuild => "job.cargo-build",
            JobKind::IcarusSimulate => "job.icarus-simulate",
            JobKind::Synthesize => "job.synthesize",
            JobKind::Mesh => "job.mesh",
            JobKind::SteadyHeat => "job.steady-heat",
            JobKind::TransientHeat => "job.transient-heat",
            JobKind::Elasticity => "job.elasticity",
            JobKind::Motion => "job.motion",
            JobKind::FabricationExport => "job.fabrication-export",
            JobKind::FabricationReadback => "job.fabrication-readback",
            JobKind::Fmi => "job.fmi",
        }
    }

    pub fn model(self) -> &'static str {
        match self {
            JobKind::NativeDc | JobKind::NativeTransient => "native circuit graph",
            JobKind::NativeBench => "native workbench: as wired and as drawn",
            JobKind::KicadErc | JobKind::KicadNetlist => "KiCad schematic",
            JobKind::Ngspice => "SPICE deck",
            JobKind::CargoBuild => "firmware crate for the selected board profile",
            JobKind::IcarusSimulate | JobKind::Synthesize => "SystemVerilog sources",
            JobKind::Mesh => "solid geometry",
            JobKind::SteadyHeat | JobKind::TransientHeat => "thermal model",
            JobKind::Elasticity => "linear-elastic model",
            JobKind::Motion => "rigid-body model",
            JobKind::FabricationExport | JobKind::FabricationReadback => "manufacturing delivery",
            JobKind::Fmi => "FMU co-simulation model",
        }
    }

    pub fn outputs(self) -> &'static [&'static str] {
        match self {
            JobKind::NativeDc => &["operating-point.json"],
            JobKind::NativeTransient => &["waveforms.csv", "events.json"],
            JobKind::NativeBench => &["as-wired.json", "as-drawn.json"],
            JobKind::KicadErc => &["erc.json"],
            JobKind::KicadNetlist => &["netlist.net"],
            JobKind::Ngspice => &["print.txt"],
            JobKind::CargoBuild => &["image.bin", "build.json"],
            JobKind::IcarusSimulate => &["trace.vcd", "log.txt"],
            JobKind::Synthesize => &["netlist.json", "timing.json"],
            JobKind::Mesh => &["mesh.bin", "quality.json"],
            JobKind::SteadyHeat | JobKind::TransientHeat => &["field.bin", "summary.json"],
            JobKind::Elasticity => &["displacement.bin", "summary.json"],
            JobKind::Motion => &["trajectory.csv", "reactions.json"],
            JobKind::FabricationExport => &["delivery.zip", "index.json"],
            JobKind::FabricationReadback => &["readback.json"],
            JobKind::Fmi => &["results.csv", "log.txt"],
        }
    }

    pub fn native(self) -> bool {
        matches!(
            self,
            JobKind::NativeDc
                | JobKind::NativeTransient
                | JobKind::NativeBench
                | JobKind::Mesh
                | JobKind::SteadyHeat
                | JobKind::TransientHeat
                | JobKind::Elasticity
                | JobKind::Motion
        )
    }

    pub fn tool(self) -> Option<&'static str> {
        match self {
            JobKind::KicadErc | JobKind::KicadNetlist => Some("kicad-cli"),
            JobKind::Ngspice => Some("ngspice"),
            JobKind::CargoBuild => Some("cargo"),
            JobKind::IcarusSimulate => Some("iverilog"),
            JobKind::Synthesize => Some("yosys"),
            JobKind::FabricationExport | JobKind::FabricationReadback => Some("ipc2581"),
            JobKind::Fmi => Some("fmi"),
            _ => None,
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub memory_bytes: u64,
    pub cores: u32,
    pub wall_ms: u64,
    pub max_inputs: usize,
}

impl Budget {
    pub const MAX_INPUTS: usize = 32;

    pub const CANCELLATION_MS: u64 = 250;

    pub const DEFAULT: Budget = Budget {
        memory_bytes: 1 << 30,
        cores: 2,
        wall_ms: 30_000,
        max_inputs: Budget::MAX_INPUTS,
    };

    pub fn for_kind(kind: JobKind) -> Budget {
        let (memory_bytes, cores, wall_ms) = match kind {
            JobKind::NativeDc | JobKind::NativeTransient | JobKind::NativeBench => {
                (512 << 20, 1, 10_000)
            }
            JobKind::KicadErc | JobKind::KicadNetlist => (1 << 30, 1, 60_000),
            JobKind::Ngspice | JobKind::IcarusSimulate | JobKind::Fmi => (2 << 30, 2, 120_000),
            JobKind::Mesh
            | JobKind::SteadyHeat
            | JobKind::TransientHeat
            | JobKind::Elasticity
            | JobKind::Motion => (4u64 << 30, 4, 300_000),
            JobKind::CargoBuild | JobKind::Synthesize => (8u64 << 30, 8, 900_000),
            JobKind::FabricationExport | JobKind::FabricationReadback => (2 << 30, 2, 120_000),
        };
        Budget {
            memory_bytes,
            cores,
            wall_ms,
            max_inputs: Budget::MAX_INPUTS,
        }
    }
}

impl Default for Budget {
    fn default() -> Budget {
        Budget::DEFAULT
    }
}

pub fn read_digest(read: &BTreeMap<String, String>) -> String {
    let mut hasher = ContentHasher::new(READ_DOMAIN);
    hasher.u64(read.len() as u64);
    for (path, digest) in read {
        hasher.str(path).str(digest);
    }
    hasher.finish().to_hex()
}

pub const TREE_FILES: usize = 256;

pub fn check_inputs(spec: &JobSpec) -> Result<(), Error> {
    if let Some(tree) = spec.settings.get("tree") {
        return check_tree(spec, tree);
    }
    let allowed = spec.limits.max_inputs.min(Budget::MAX_INPUTS);
    refuse_excess(spec, allowed, "input handles")
}

fn check_tree(spec: &JobSpec, tree: &serde_json::Value) -> Result<(), Error> {
    let folder = tree
        .as_str()
        .map(|folder| folder.trim_end_matches('/'))
        .filter(|folder| {
            !folder.is_empty()
                && !folder.starts_with('/')
                && folder
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")
                && !folder.chars().any(char::is_control)
        })
        .ok_or_else(|| {
            Error::Refused(format!(
                "{} names the tree {tree}, which is not a package folder",
                spec.kind.id()
            ))
        })?;
    let prefix = format!("{folder}/");
    let outside: Vec<&str> = spec
        .read
        .keys()
        .filter(|path| !path.starts_with(&prefix) || path.len() == prefix.len())
        .map(String::as_str)
        .collect();
    if !outside.is_empty() {
        return Err(Error::Refused(format!(
            "{} reads the tree {prefix} as one input, and {} lie outside it: {}",
            spec.kind.id(),
            outside.len(),
            outside.join(", ")
        )));
    }
    refuse_excess(spec, TREE_FILES, &format!("files in the tree {prefix}"))
}

fn refuse_excess(spec: &JobSpec, allowed: usize, what: &str) -> Result<(), Error> {
    if spec.read.len() <= allowed {
        return Ok(());
    }
    let excess: Vec<&str> = spec
        .read
        .keys()
        .skip(allowed)
        .map(String::as_str)
        .collect();
    Err(Error::Refused(format!(
        "{} declares {} {what} but at most {allowed} are admitted; remove {} from the reviewed \
         closure: {}",
        spec.kind.id(),
        spec.read.len(),
        excess.len(),
        excess.join(", ")
    )))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: JobKind,
    pub model: String,
    pub inputs: Vec<String>,
    pub tool: Option<Tool>,
    pub outputs: Vec<&'static str>,
    pub limits: Budget,
    pub unavailable: Vec<String>,
}

impl Plan {
    pub fn available(&self) -> bool {
        self.unavailable.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub id: &'static str,
    pub version: Option<String>,
    pub provider: Option<String>,
    pub self_tested: bool,
}

pub trait Jobs {
    fn capabilities(&self) -> Vec<Capability>;
    fn provider_key(&self, _kind: JobKind) -> Option<String> {
        None
    }
    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error>;
    fn cancel(&self, running: &Running) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoJobs;

impl Jobs for NoJobs {
    fn capabilities(&self) -> Vec<Capability> {
        KINDS
            .into_iter()
            .map(|kind| Capability {
                id: kind.id(),
                available: false,
                reason: Some(match kind.tool() {
                    Some(tool) => format!("no reviewed {tool} adapter is configured here"),
                    None => "no job runner is configured for this session".to_owned(),
                }),
            })
            .collect()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        Err(Error::Unavailable {
            capability: spec.kind.id(),
            reason: "no job runner is configured for this session".to_owned(),
        })
    }

    fn cancel(&self, _running: &Running) -> Result<(), Error> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Running {
    pub id: u64,
    pub kind: JobKind,
    pub read_digest: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub running: Running,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Completed {
        outputs: BTreeMap<String, Vec<u8>>,
        diagnostics: Vec<String>,
        tool: Option<Tool>,
    },
    Failed(String),
    Cancelled,
    Unavailable(String),
}

impl Outcome {
    pub fn outputs(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        match self {
            Outcome::Completed { outputs, .. } => Some(outputs),
            _ => None,
        }
    }

    pub fn refusal(&self) -> Option<String> {
        match self {
            Outcome::Completed { .. } => None,
            Outcome::Failed(detail) => Some(format!("the run failed: {detail}")),
            Outcome::Cancelled => Some("the run was cancelled".to_owned()),
            Outcome::Unavailable(detail) => Some(format!("the run never started: {detail}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Landed {
    Current {
        result: ObjectRef,
    },
    Superseded {
        result: ObjectRef,
        newer: ObjectRef,
    },
    Stale {
        reason: String,
    },
}

#[derive(Clone, Debug)]
struct Pending {
    running: Running,
    settings: String,
    target: u64,
    captured: u64,
    experiment: String,
    expect: Vec<&'static str>,
}

#[derive(Debug)]
pub struct Ledger {
    project: ProjectId,
    heads: Heads<u64>,
    targets: BTreeMap<u64, ObjectRef>,
    ids: BTreeMap<ObjectRef, u64>,
    pending: BTreeMap<u64, Pending>,
    results: BTreeMap<ProductKey, ObjectRef>,
    next_target: u64,
}

impl Ledger {
    pub fn new(project: ProjectId) -> Ledger {
        Ledger {
            project,
            heads: Heads::new(),
            targets: BTreeMap::new(),
            ids: BTreeMap::new(),
            pending: BTreeMap::new(),
            results: BTreeMap::new(),
            next_target: 0,
        }
    }

    fn intern(&mut self, target: &ObjectRef) -> u64 {
        if let Some(id) = self.ids.get(target) {
            return *id;
        }
        let id = self.next_target;
        self.next_target += 1;
        self.ids.insert(target.clone(), id);
        self.targets.insert(id, target.clone());
        id
    }

    pub fn advance(&mut self, target: &ObjectRef) -> u64 {
        let id = self.intern(target);
        self.heads.advance(id)
    }

    pub fn generation(&self, target: &ObjectRef) -> u64 {
        match self.ids.get(target) {
            Some(id) => self.heads.generation(*id),
            None => 0,
        }
    }

    pub fn start(
        &mut self,
        running: &Running,
        target: &ObjectRef,
        experiment: &str,
        spec: &JobSpec,
    ) -> u64 {
        let id = self.intern(target);
        let captured = self.heads.generation(id);
        self.pending.insert(
            running.id,
            Pending {
                target: id,
                captured,
                running: running.clone(),
                settings: spec.settings.to_string(),
                experiment: experiment.to_owned(),
                expect: spec.expect.clone(),
            },
        );
        captured
    }

    pub fn land(&mut self, reply: Reply, now_current: bool) -> Landed {
        if self.pending.get(&reply.running.id).is_some_and(|p| p.running != reply.running) {
            return Landed::Stale {
                reason: "the reply does not match the job and inputs dispatched under this id".into(),
            };
        }
        let Some(pending) = self.pending.remove(&reply.running.id) else {
            return Landed::Stale {
                reason: format!(
                    "run {} was not started by this ledger, so its inputs are unknown",
                    reply.running.id
                ),
            };
        };
        if let Some(reason) = reply.outcome.refusal() {
            return Landed::Stale { reason };
        }
        if let Some(outputs) = reply.outcome.outputs() {
            let missing: Vec<&str> = pending
                .expect
                .iter()
                .filter(|name| !outputs.contains_key(**name))
                .copied()
                .collect();
            if !missing.is_empty() {
                return Landed::Stale {
                    reason: format!(
                        "the run produced {} but {} was expected; nothing is published from a \
                         malformed reply",
                        outputs.keys().cloned().collect::<Vec<_>>().join(", "),
                        missing.join(", ")
                    ),
                };
            }
        }
        let Some(target) = self.targets.get(&pending.target).cloned() else {
            return Landed::Stale {
                reason: "the target this run answered for is no longer read".to_owned(),
            };
        };
        let key = reply_key(&pending, &reply);
        let result = match ObjectRef::result(
            &self.project,
            &pending.experiment,
            &key.0.to_hex(),
        ) {
            Ok(result) => result,
            Err(error) => {
                return Landed::Stale {
                    reason: error.to_string(),
                };
            }
        };
        if !now_current && self.heads.generation(pending.target) == pending.captured {
            self.heads.advance(pending.target);
        }
        let placed = self.heads.offer(pending.target, pending.captured, key);
        self.results.insert(key, result.clone());
        match placed {
            Placed::Current => Landed::Current { result },
            Placed::Older => {
                let current = self.heads.current(pending.target);
                let newer = current
                    .and_then(|key| self.results.get(&key).cloned())
                    .unwrap_or(target);
                Landed::Superseded { result, newer }
            }
        }
    }

    pub fn current(&self, target: &ObjectRef) -> Option<&ObjectRef> {
        let id = self.ids.get(target)?;
        let key = self.heads.current(*id)?;
        self.results.get(&key)
    }

    pub fn superseded(&self, target: &ObjectRef) -> Vec<&ObjectRef> {
        let Some(id) = self.ids.get(target) else {
            return Vec::new();
        };
        self.heads
            .older(*id)
            .iter()
            .filter_map(|(_, key)| self.results.get(key))
            .collect()
    }

    pub fn in_flight(&self) -> Vec<u64> {
        self.pending.keys().copied().collect()
    }

    pub fn forget(&mut self, running: &Running) -> bool {
        self.pending.remove(&running.id).is_some()
    }

    pub fn targets(&self) -> BTreeSet<&ObjectRef> {
        self.ids.keys().collect()
    }
}

fn reply_key(pending: &Pending, reply: &Reply) -> ProductKey {
    let mut hasher = ContentHasher::new(REPLY_DOMAIN);
    hasher
        .str(&pending.experiment)
        .u64(pending.captured)
        .str(&pending.settings)
        .str(reply.running.kind.id())
        .str(&reply.running.read_digest);
    if let Some(outputs) = reply.outcome.outputs() {
        hasher.u64(outputs.len() as u64);
        for (name, bytes) in outputs {
            hasher.str(name).u64(bytes.len() as u64).bytes(bytes);
        }
    } else {
        hasher.u64(0);
    }
    ProductKey(hasher.finish())
}
