//! Ailuros 22. Hardware evidence enters through an explicit operator
//! observation. Opening, regenerating or accepting a report grants neither
//! permission nor access to a cable. A required choice can be withdrawn.
use crate::{
    acceptance::campaign::{self, Pins},
    dependencies::{Review, Tri},
    session::{Edit, Session, sha256_hex},
};
use lince_ailuros_package::{Inventory, Role};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const OBSERVATIONS: &str = "evidence/fpga/";
pub const CHOICE: &str = "ailuros.fpga-choice/1";
pub const CHOICES: &str = "requirements/fpga/";
pub const INVENTORY: &str = "requirements/dependencies.json";
pub const DECISIONS: &str = "requirements/decisions.json";
pub const RECORD: &str = "ailuros.fpga-programming/1";
pub const STEPS: [&str; 8] = [
    "core",
    "device",
    "cells",
    "synthesis",
    "placement",
    "routing",
    "bitstream",
    "programming",
];
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rebuild {
    pub study: String,
    pub source: String,
    pub image: String,
    pub target: String,
    /// SHA-256 of each provider after selection. Placement and routing may
    /// use the same program. No provider path travels with a project.
    pub tools: Pins,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Programming {
    pub id: String,
    pub study: String,
    pub operator: String,
    pub recorded: String,
    pub serial: String,
    pub programmer: String,
    pub programmer_sha256: String,
    pub image_sha256: String,
    pub readback_sha256: String,
    pub offline: bool,
    pub method: String,
    pub tile_run: String,
    pub energy_run: String,
}
fn digest(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl Programming {
    pub fn path(id: &str) -> String {
        format!("{OBSERVATIONS}{id}.json")
    }
    pub fn validate(&self, s: &Session) -> Result<(), String> {
        for id in [&self.id, &self.study, &self.tile_run, &self.energy_run] {
            campaign::name(id)?
        }
        for (label, value) in [
            ("operator", &self.operator),
            ("time", &self.recorded),
            ("serial", &self.serial),
            ("programmer", &self.programmer),
            ("method", &self.method),
        ] {
            campaign::label(label, value)?
        }
        if !digest(&self.programmer_sha256)
            || !digest(&self.readback_sha256)
            || !digest(&self.image_sha256)
        {
            return Err("Supply lowercase SHA-256 values for programmer, intended image and physical readback.".into());
        }
        let (tile, p) = campaign::observation(s, &self.tile_run)?;
        let (energy, e) = campaign::observation(s, &self.energy_run)?;
        p.build.unit(&self.serial)?;
        if p.rule.unit != "pair24"
            || !matches!(e.rule.unit.as_str(), "W" | "J")
            || p.workload != e.workload
            || p.build != e.build
            || tile.recorded != energy.recorded
            || tile.duration_ns != energy.duration_ns
        {
            return Err(
                "Use pair24 output and W or J observations of this board in one workload session."
                    .into(),
            );
        }
        Ok(())
    }
    pub fn keep(&self, s: &mut Session) -> Result<(), String> {
        self.validate(s)?;
        campaign::keep(s, &Self::path(&self.id), RECORD, Role::Evidence, self)
    }
    pub fn read(s: &Session, id: &str) -> Result<Self, String> {
        campaign::name(id)?;
        let (obs, _) = campaign::read::<Self>(s, &Self::path(id), RECORD, Role::Evidence)?;
        if obs.id != id {
            return Err("Programming record identity changed.".into());
        }
        obs.validate(s)?;
        Ok(obs)
    }
}

/// Evaluate every dependency of an operation, including secondary tools.
/// A substitution can be reviewed as a new actual route. Evidence about
/// an alternative never makes a server-dependent route independent.
pub fn independence(
    inv: &Inventory,
    review: &Review,
    build: &Rebuild,
    obs: &Programming,
) -> Result<Vec<String>, String> {
    if !obs.offline {
        return Err("The programmer required an external account, service or permission.".into());
    }
    if obs.study != build.study
        || obs.image_sha256 != build.image
        || obs.readback_sha256 != build.image
        || !digest(&build.image)
    {
        return Err(
            "The intended image, independent rebuild and programming readback must agree.".into(),
        );
    }
    let mut accepted = vec![];
    for step in STEPS {
        let operation = format!("fpga.{}.{step}", build.study);
        let required = match step {
            "core" => Some(build.source.as_str()),
            "device" => None,
            "programming" => Some(obs.programmer_sha256.as_str()),
            _ => Some(
                build
                    .tools
                    .get(step)
                    .ok_or_else(|| format!("Missing rebuild provider for {step}."))?
                    .as_str(),
            ),
        };
        let mut matched = false;
        for item in inv
            .items
            .iter()
            .filter(|item| item.affects.contains(&operation))
        {
            let fail = |message: &str| format!("{operation} · {} · {message}", item.id);
            let decision = review
                .decision(&item.id)
                .ok_or_else(|| fail("review its terms"))?;
            let at = item.sha256.as_deref().unwrap_or(&item.revision);
            if item.is_unresolved()
                || !decision.accepted
                || review.recorded_at(&item.id) != Some(at)
                || review.status(&item.id).available != Tri::Yes
            {
                return Err(fail("needs a current accepted and obtainable dependency."));
            }
            if let Some(control) = decision.obligations.iter().find(|d| d.kind.blocks()) {
                return Err(fail(control.kind.why()));
            }
            let applies = match step {
                "device" => item.revision == build.target,
                "programming" => item.id == obs.programmer && item.sha256.as_deref() == required,
                _ => item.sha256.as_deref() == required,
            };
            matched |= applies;
            accepted.push(format!(
                "{operation} · {} at {at} · {} · reviewed by {}",
                item.id, item.license, decision.recorded_by
            ))
        }
        if !matched {
            return Err(format!(
                "Declare {operation} for {}.",
                required.unwrap_or(if step == "device" {
                    &build.target
                } else {
                    "the hashed technology library"
                })
            ));
        }
    }
    Ok(accepted)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub schema: String,
    pub study: String,
    pub required: bool,
    pub observation: String,
    pub digests: BTreeMap<String, String>,
}
impl Choice {
    pub fn path(id: &str) -> String {
        format!("{CHOICES}{id}.json")
    }
    pub fn review(&self, s: &Session) -> Result<Vec<String>, String> {
        campaign::name(&self.study)?;
        if self.schema != CHOICE {
            return Err("Unknown FPGA choice schema.".into());
        }
        if !self.required {
            return Ok(vec!["Experimental. Keep the purchased host.".into()]);
        }
        let record = Programming::read(s, &self.observation)?;
        let root = format!("logic/{}/", self.study);
        let rebuild_path = format!("{root}rebuild.json");
        for p in [
            Programming::path(&record.id),
            INVENTORY.into(),
            DECISIONS.into(),
            rebuild_path.clone(),
            format!("{root}design.bin"),
            format!("{root}routing.report.json"),
            format!("{root}rebuild.report.json"),
        ] {
            if !self.digests.contains_key(&p) {
                return Err(format!("Missing required dependency {p}."));
            }
        }
        let stale = s.stale_derivations();
        for (p, hash) in &self.digests {
            if let Some(reason) = stale.get(p) {
                return Err(format!("Recompute {p} for the required FPGA · {reason}"));
            }
            if s.sources()
                .get(p)
                .is_none_or(|member| member.digest != *hash)
            {
                return Err(format!(
                    "Re-evaluate FPGA {} after the change to {p}.",
                    self.study
                ));
            }
        }
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).ok_or("Missing inventory.")?)
            .map_err(|e| e.to_string())?;
        let build: Rebuild =
            serde_json::from_slice(s.bytes_of(&rebuild_path).ok_or("Missing rebuild.")?)
                .map_err(|e| e.to_string())?;
        if build.study != self.study
            || build.image
                != sha256_hex(
                    s.bytes_of(&format!("{root}design.bin"))
                        .ok_or("Missing image.")?,
                )
        {
            return Err("The choice does not match this device image.".into());
        }
        self.verify_reports(s, &record, &build)?;
        independence(&inv, &s.verified_review(), &build, &record)
    }
    pub fn edit(&self, s: &mut Session) -> Result<(), String> {
        self.review(s)?;
        let preview = s
            .preview(&Edit::Source {
                path: Self::path(&self.study),
                bytes: serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
            })
            .map_err(|e| e.to_string())?;
        s.apply(preview).map_err(|e| e.to_string())?;
        Ok(())
    }
}
pub fn open_choices(s: &Session) -> Vec<String> {
    s.sources()
        .iter()
        .filter(|(p, _)| p.starts_with(CHOICES))
        .filter_map(|(p, v)| {
            let result = serde_json::from_slice::<Choice>(&v.bytes)
                .map_err(|e| e.to_string())
                .and_then(|choice| {
                    if v.role != Role::Source || *p != Choice::path(&choice.study) {
                        return Err("Review FPGA choice identity.".into());
                    }
                    choice.review(s).map(|_| ())
                });
            result.err().map(|e| format!("{p} · {e}"))
        })
        .collect()
}

#[derive(Deserialize)]
struct Receipt {
    study: String,
    phase: String,
    passed: bool,
    inputs: Pins,
    files: Pins,
    producer: String,
}
#[derive(Deserialize)]
struct Binding {
    source: String,
    host: String,
    mode: String,
    run: String,
    boundary: String,
    slot: String,
    tolerance: u8,
}
#[derive(Deserialize)]
struct Recipe {
    data: Binding,
}
#[derive(Deserialize)]
struct Route {
    registered: bool,
    target: String,
    margin_ns: Option<f64>,
    crossings: Vec<String>,
    bridge: Links,
}
#[derive(Deserialize)]
struct Links {
    mapping: Pins,
    gaps: Vec<String>,
}

impl Choice {
    fn verify_reports(
        &self,
        s: &Session,
        record: &Programming,
        build: &Rebuild,
    ) -> Result<(), String> {
        let prefix = format!("logic/{}/", self.study);
        let source = format!("experiments/logic.{}.study.json", self.study);
        let load = |p: &str| -> Result<&[u8], String> {
            let file = s.sources().get(p).ok_or_else(|| format!("Missing {p}"))?;
            if self.digests.get(p) != Some(&file.digest) {
                return Err(format!("Review the dependency on {p}."));
            }
            Ok(&file.bytes)
        };
        let recipe: Recipe = serde_json::from_slice(load(&source)?).map_err(|e| e.to_string())?;
        let c = recipe.data;
        if c.mode != "measured" || sha256_hex(load(&c.source)?) != build.source {
            return Err("Rebuild the exact measured design.".into());
        }
        let route: Route = serde_json::from_slice(load(&format!("{prefix}implementation.json"))?)
            .map_err(|e| e.to_string())?;
        if route.target != build.target
            || !route.crossings.is_empty()
            || route.margin_ns.is_none_or(|v| v < 0. || !v.is_finite())
            || !route.bridge.gaps.is_empty()
            || route.bridge.mapping.len() != 24 + usize::from(route.registered)
        {
            return Err(
                "Review the target, timing margin, clock crossings and physical pin links.".into(),
            );
        }
        let mut steps = vec![
            ("elaboration", "elaborated.sv.txt"),
            ("icarus", "pixels.vcd"),
            ("synthesis", "netlist.json"),
            ("routing", "timing.json"),
            ("bitstream", "design.bin"),
            ("rebuild", "rebuild.json"),
        ];
        if route.registered {
            steps.push(("registered", "registered.vcd"))
        }
        for (phase, artifact) in steps {
            let path = format!("{prefix}{phase}.report.json");
            let r: Receipt = serde_json::from_slice(load(&path)?).map_err(|e| e.to_string())?;
            let member = &s.sources()[&path];
            if r.study != self.study
                || r.phase != phase
                || !r.passed
                || !r.inputs.contains_key(&source)
                || !r.files.contains_key(&format!("{prefix}{artifact}"))
                || member.role != Role::Derived
                || member.producer.as_ref() != Some(&r.producer)
                || r.inputs.keys().ne(member.inputs.iter())
            {
                return Err(format!("Review {phase} for the selected study."));
            }
            for (file, hash) in r.inputs.iter().chain(&r.files) {
                if self.digests.get(file) != Some(hash) {
                    return Err(format!("Stale {phase} dependency {file}."));
                }
            }
        }
        let (host, plan) = campaign::observation(s, &c.run)?;
        let (tile, actual) = campaign::observation(s, &record.tile_run)?;
        let (energy, measurement) = campaign::observation(s, &record.energy_run)?;
        for (run, definition) in [(&host, &plan), (&tile, &actual), (&energy, &measurement)] {
            load(&campaign::Run::path(&run.id))?;
            load(&campaign::Plan::path(&definition.id))?;
        }
        plan.build.fitted(s, &c.host)?;
        if plan.rule.unit != "pair8"
            || actual.workload != plan.workload
            || actual.build.fitted(s, &record.serial)? != c.slot
            || measurement.rule.quantity != c.boundary
            || host.trace.len() != tile.trace.len()
        {
            return Err(
                "Match the purchased workload, module slot, energy boundary and sample count."
                    .into(),
            );
        }
        for (index, (a, b)) in host.trace.iter().zip(&tile.trace).enumerate() {
            if a.error != 0.
                || b.error != 0.
                || a.value.fract() != 0.
                || b.value.fract() != 0.
                || !(0.0..=65535.).contains(&a.value)
                || !(0.0..=16777215.).contains(&b.value)
            {
                return Err(format!(
                    "Use exact packed input and output at sample {index}."
                ));
            }
            let input = a.value as u32;
            let observed = b.value as u32;
            let expected =
                lince_mixed_signal::hdl::saturating_reference((input >> 8) as u8, input as u8);
            if observed >> 8 != input || expected.abs_diff(observed as u8) > c.tolerance {
                return Err(format!(
                    "Physical comparison first differs at sample {index}."
                ));
            }
        }
        energy_interval(&energy, &measurement.rule.unit)?;
        Ok(())
    }
}
/// Joules at the stated whole-module boundary. Integrate a sampled trace
/// with linear interpolation, carrying absolute errors through both bounds.
pub fn energy_interval(run: &campaign::Run, unit: &str) -> Result<[f64; 2], String> {
    run.validate()?;
    let samples = &run.trace;
    let endpoint = |v: &campaign::Sample, sign: f64| v.value + sign * v.error;
    let joules = |sign: f64| -> Result<f64, String> {
        let value = match unit {
            "J" if samples.len() == 1 && samples[0].ns == run.duration_ns => {
                endpoint(&samples[0], sign)
            }
            "W" if samples.first().is_some_and(|v| v.ns == 0)
                && samples.last().is_some_and(|v| v.ns == run.duration_ns) =>
            {
                samples
                    .windows(2)
                    .map(|w| {
                        0.5e-9
                            * (w[1].ns - w[0].ns) as f64
                            * (endpoint(&w[0], sign) + endpoint(&w[1], sign))
                    })
                    .sum()
            }
            _ => {
                return Err(
                    "Measure J at the end of the tile or W from zero through its end.".into(),
                );
            }
        };
        if !value.is_finite() || value < 0. {
            return Err("Use a finite nonnegative whole-module energy interval.".into());
        }
        Ok(value)
    };
    Ok([joules(-1.)?, joules(1.)?])
}
