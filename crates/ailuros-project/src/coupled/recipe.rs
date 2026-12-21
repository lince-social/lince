//! An editable assembly experiment. Port numbers are local to a particular
//! compilation. Persist the placement and port identities and resolve them
//! afresh on every preview, edit, replay and restore.

mod device;
pub use device::place_device;

use super::{Edge, Graph, Interpolation, Marked, Refusal, RunMetadata, Sign, Trace};
use crate::{
    assembly_experiment::refusal_text,
    endpoints::{self, Device},
    objects::{Discipline, ObjectKey, ObjectRef},
    session::Session,
};
use lince_kernel::ports::{Data, End, Kind, Port, convention};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub slot: String,
    pub port: String,
    pub label: String,
}

pub fn path(id: &str) -> Result<String, String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(
            "Name the experiment with up to 64 letters, digits, underscores or hyphens.".into(),
        );
    }
    Ok(format!("experiments/{id}.coupled.json"))
}

fn quantity(port: &Port) -> String {
    match &port.kind {
        Kind::Signal(Data::Real(unit)) => unit.clone(),
        Kind::Signal(_) => "1".into(),
        Kind::Terminal(d) => d.ports().name.into(),
        Kind::Stream(format) => format.clone(),
    }
}

fn describe(key: &str, p: &Port) -> String {
    let value = match &p.kind {
        Kind::Terminal(domain) => convention(*domain),
        _ => p.across(),
    };
    format!("{key}.{} · {} · {value}", p.name, p.direction)
}

impl Endpoint {
    fn resolve<'a>(&self, devices: &'a [Device]) -> Result<(&'a Device, &'a Port), String> {
        devices
            .iter()
            .find_map(|d| {
                if d.slot.to_string() != self.slot {
                    return None;
                }
                let at = d.ports.iter().position(|id| id.to_string() == self.port)?;
                Some((d, d.interface.port(u16::try_from(at).ok()?)?))
            })
            .ok_or_else(|| {
                format!(
                    "{} was removed or exchanged. Bind its replacement explicitly.",
                    self.label
                )
            })
    }

    /// Inspect an individual end even while the other end, sign or
    /// interval of the proposed connection is invalid.
    pub fn lookup(s: &Session, label: &str) -> Result<Self, String> {
        let devices = endpoints::devices(s.scene()).map_err(|e| e.to_string())?;
        Self::named(&devices, label.trim())
    }

    fn named(devices: &[Device], label: &str) -> Result<Self, String> {
        let mut found = None;
        for d in devices {
            for p in &d.interface.ports {
                if format!("{}.{}", d.key, p.name) != label {
                    continue;
                }
                if found.is_some() {
                    return Err(format!(
                        "Ambiguous port {label}. Give its placement a unique key."
                    ));
                }
                found = Some(Self {
                    slot: d.slot.to_string(),
                    port: d.ports[usize::from(p.id)].to_string(),
                    label: label.into(),
                });
            }
        }
        found.ok_or_else(|| {
            format!("No assembly port named {label}. Choose a keyed device and its declared port.")
        })
    }

    pub fn placement(&self, s: &Session) -> Result<(ObjectRef, String), String> {
        let devices = endpoints::devices(s.scene()).map_err(|e| e.to_string())?;
        let (d, p) = self.resolve(&devices)?;
        let object = ObjectRef::new(
            s.project().clone(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Placement(d.slot),
        )
        .map_err(|e| e.to_string())?;
        Ok((object, describe(&d.key, p)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub from: Endpoint,
    pub to: Endpoint,
    pub frame: String,
    pub negated: bool,
    pub sample_ns: u64,
    pub delay_ns: u64,
}

impl Binding {
    pub fn new(
        s: &Session,
        from: &str,
        to: &str,
        frame: &str,
        sign: &str,
        sample: &str,
        delay: &str,
    ) -> Result<Self, String> {
        let devices = endpoints::devices(s.scene()).map_err(|e| e.to_string())?;
        Ok(Self {
            from: Endpoint::named(&devices, from.trim())?,
            to: Endpoint::named(&devices, to.trim())?,
            frame: frame.trim().into(),
            negated: match sign.trim() {
                "+" => false,
                "-" => true,
                _ => return Err("Use + for the stated sign or − (type -) to negate.".into()),
            },
            delay_ns: delay
                .trim()
                .parse()
                .map_err(|_| "Enter the transport delay in whole nanoseconds.")?,
            sample_ns: sample
                .trim()
                .parse()
                .map_err(|_| "Enter the exchange interval in whole nanoseconds.")?,
        })
    }

    fn edge(&self, devices: &[Device]) -> Result<Edge, String> {
        let (a, p) = self.from.resolve(devices)?;
        let (b, q) = self.to.resolve(devices)?;
        let why = |why: &str| format!("{} → {} · {why}", describe(&a.key, p), describe(&b.key, q));
        if self.frame.is_empty()
            || self.frame.len() > 120
            || self.frame.chars().any(char::is_control)
        {
            return Err(why("Name the common coordinate frame."));
        }
        if self.negated && !matches!(p.kind, Kind::Signal(Data::Real(_) | Data::Int)) {
            return Err(why(
                "Only a numeric directed signal can be negated. Terminal currents are signed into their devices.",
            ));
        }
        let mut edge = Edge::new(
            End {
                device: a.id,
                port: p.id,
            },
            End {
                device: b.id,
                port: q.id,
            },
            &quantity(p),
            self.sample_ns,
        );
        edge.sign = if self.negated {
            Sign::Negated
        } else {
            Sign::Positive
        };
        edge.delay_ns = self.delay_ns;
        edge.frame = self.frame.clone();
        Ok(edge)
    }
}

/// Recorded inputs are numeric project observations only. No device URL,
/// live handle, camera image or credential can be stored in the recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stimulus {
    pub recording: Option<String>,
    pub supply_v: f64,
    pub current_a: f64,
    pub loop_ohm: f64,
    pub seconds: f64,
    pub tolerance_j: f64,
}

impl Default for Stimulus {
    fn default() -> Self {
        Self {
            recording: None,
            supply_v: 5.,
            current_a: 2.,
            loop_ohm: 0.2,
            seconds: 1.,
            tolerance_j: 0.001,
        }
    }
}

impl Stimulus {
    pub fn parse(values: &str, recording: &str) -> Result<Self, String> {
        let parts = values
            .split_whitespace()
            .map(|s| s.parse::<f64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Use numbers for V, A, Ω, s and J.")?;
        let [supply_v, current_a, loop_ohm, seconds, tolerance_j] =
            <[f64; 5]>::try_from(parts).map_err(|_| "Enter five numbers in V, A, Ω, s and J.")?;
        let recording = (!recording.trim().is_empty()).then(|| recording.trim().to_string());
        Ok(Self {
            recording,
            supply_v,
            current_a,
            loop_ohm,
            seconds,
            tolerance_j,
        })
    }
    pub fn numbers(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.supply_v, self.current_a, self.loop_ohm, self.seconds, self.tolerance_j
        )
    }
    pub fn input(&self, s: &Session) -> Result<Trace, String> {
        if ![
            self.supply_v,
            self.current_a,
            self.loop_ohm,
            self.seconds,
            self.tolerance_j,
        ]
        .iter()
        .all(|v| v.is_finite() && *v >= 0.)
            || !(1e-9..=86400.).contains(&self.seconds)
            || self.tolerance_j <= 0.
        {
            return Err("Use finite nonnegative circuit data, a positive tolerance and a duration of 1 ns to 24 h.".into());
        }
        let metadata = RunMetadata {
            source: if self.recording.is_some() {
                "recorded".into()
            } else {
                "synthetic".into()
            },
            revision: 1,
            clock_origin: "run start".into(),
            interpolation: Interpolation::Constant,
            assumptions: BTreeMap::from([("loop_ohm".into(), self.loop_ohm)]),
            absolute_error: BTreeMap::from([("J".into(), self.tolerance_j)]),
        };
        if let Some(path) = &self.recording {
            if !path.starts_with("evidence/")
                || !path.ends_with(".csv")
                || path.contains("..")
                || path.contains('\\')
            {
                return Err("Choose a retained CSV under evidence/.".into());
            }
            let bytes = s
                .bytes_of(path)
                .ok_or_else(|| format!("The project has no retained recording at {path}."))?;
            if bytes.len() > 4 * 1024 * 1024 {
                return Err("Select up to 4 MiB of numeric observations.".into());
            }
            let trace = Trace::from_csv(bytes, metadata).map_err(|e| e.to_string())?;
            if trace.rows.len() < 2
                || trace.rows.len() > 65536
                || trace.rows[0].0 != 0
                || trace.rows.last().is_none_or(|r| r.0 > 86_400_000_000_000)
            {
                return Err(
                    "Use 2 to 65,536 increasing samples from time zero within 24 h.".into(),
                );
            }
            for (key, unit) in [("supply", "V"), ("current", "A"), ("load", "V")] {
                if trace.columns.iter().filter(|k| k.as_str() == key).count() != 1
                    || !trace
                        .columns
                        .iter()
                        .zip(&trace.units)
                        .any(|(k, u)| k == key && u == unit)
                {
                    return Err(format!("The recording needs one {key}_{unit} column."));
                }
            }
            return Ok(trace);
        }
        let load = self.supply_v - self.current_a * self.loop_ohm;
        if !load.is_finite() || load < 0. {
            return Err("The ideal load would require a negative terminal voltage.".into());
        }
        let held = vec![self.supply_v, self.current_a, load];
        Ok(Trace {
            columns: vec!["supply".into(), "current".into(), "load".into()],
            units: vec!["V".into(), "A".into(), "V".into()],
            metadata,
            rows: vec![
                (0, held.clone()),
                ((self.seconds * 1e9).round() as u64, held),
            ],
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    schema: Schema,
    pub links: Vec<Binding>,
    pub source: Stimulus,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Schema {
    #[default]
    #[serde(rename = "lince.coupled/1")]
    Assembly,
}

impl Recipe {
    pub fn read(s: &Session, id: &str) -> Result<Self, String> {
        let path = path(id)?;
        let Some(bytes) = s.bytes_of(&path) else {
            return Ok(Self::default());
        };
        let recipe: Self = serde_json::from_slice(bytes).map_err(|e| format!("{path} · {e}"))?;
        if recipe.links.len() > 1024 {
            return Err("An experiment may bind up to 1024 port pairs.".into());
        }
        Ok(recipe)
    }
    pub fn write(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(&self).map_err(|e| e.to_string())
    }
    pub fn ports(s: &Session) -> Result<String, String> {
        let devices = endpoints::devices(s.scene()).map_err(|e| e.to_string())?;
        let mut lines = Vec::new();
        for d in &devices {
            for p in &d.interface.ports {
                lines.push(describe(&d.key, p));
            }
        }
        if lines.is_empty() {
            return Err(
                "Give the assembly devices placement keys and declared ports first.".into(),
            );
        }
        Ok(lines.join("\n"))
    }
    pub fn graph(&self, s: &Session) -> Result<Graph, String> {
        let experiment = s.assembly_experiment().map_err(|e| e.to_string())?;
        let mut graph = experiment.graph;
        let devices = endpoints::devices(s.scene()).map_err(|e| e.to_string())?;
        if graph.nodes.is_empty() {
            return Err("The assembly has no keyed devices.".into());
        }
        for link in &self.links {
            let edge = link.edge(&devices)?;
            if graph
                .edges
                .iter()
                .any(|e| e.from == edge.from && e.to == edge.to)
            {
                return Err(format!(
                    "{} → {} is already joined in this assembly or experiment.",
                    link.from.label, link.to.label
                ));
            }
            graph.edges.push(edge);
        }
        Ok(graph)
    }

    pub fn inspect(&self, s: &Session) -> Result<String, String> {
        let experiment = s.assembly_experiment().map_err(|e| e.to_string())?;
        let mut lines = vec![Self::ports(s)?];
        for skipped in experiment.skipped {
            lines.push(format!("Omitted contact · {skipped}"));
        }
        lines.extend(self.links.iter().enumerate().map(|(i, link)| {
            format!(
                "Binding {} · {} → {}",
                i + 1,
                link.from.label,
                link.to.label
            )
        }));
        lines.push(match self.source.input(s) {
            Ok(t) => format!(
                "{} · {} rows · {} · {} · {} Ω",
                t.metadata.source,
                t.rows.len(),
                self.source.recording.as_deref().unwrap_or("ideal load"),
                Marked::ExternallySupplied.label(),
                self.source.loop_ohm
            ),
            Err(why) => format!("Source unavailable · {why}"),
        });
        match self.graph(s) {
            Ok(graph) => {
                for p in super::preview(&graph) {
                    lines.push(p.summary);
                }
                match super::compile(&graph) {
                    Ok(c) => lines.push(format!(
                        "{} physical nodes · {} solver groups · {} signal writers · causal order {}",
                        c.nodes.len(), c.groups.len(),
                        c.writers.len(),
                        c.order
                            .iter()
                            .filter_map(|id| graph.nodes.iter().find(|n| n.device == *id))
                            .map(|n| n.name.as_str())
                            .collect::<Vec<_>>()
                            .join(" → ")
                    )),
                    Err(f) => lines.extend(f.iter().map(refusal_text)),
                }
            }
            Err(why) => lines.push(format!("Cannot run · {why}")),
        }
        Ok(lines.join("\n"))
    }

    /// Allow a partial circuit to be edited one lead at a time. Execution
    /// still requires the return and all the compiler's other checks.
    pub fn propose(&self, s: &Session, binding: &Binding) -> Result<(Self, String), String> {
        if self.links.len() >= 1024 {
            return Err("Remove a binding before adding another.".into());
        }
        let mut recipe = self.clone();
        recipe.links.push(binding.clone());
        let graph = recipe.graph(s)?;
        let preview = super::preview(&graph).pop().ok_or("No proposed edge")?;
        let descriptions =
            [&binding.from, &binding.to].map(|e| e.placement(s).map(|(_, line)| line));
        let [a, b] = descriptions;
        let mut detail = format!("{}\n{}\n{}", a?, b?, preview.summary);
        if let Err(problems) = super::compile(&graph) {
            for problem in &problems {
                detail.push_str(&format!("\n{}", refusal_text(problem)))
            }
            if problems.iter().any(|p| {
                !matches!(
                    p,
                    Refusal::OpenReturn { .. }
                        | Refusal::Ports {
                            refused: lince_kernel::ports::Refused::Cycle { .. },
                            ..
                        }
                )
            }) {
                return Err(detail);
            }
            detail.push_str(
                "\nProvisional binding. Complete the return and select solver models. An instantaneous cycle will block launch.",
            );
        }
        Ok((recipe, detail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assembly_recipe_keeps_stable_port_ids_and_the_operator_bound() {
        let endpoint = |p: &str| Endpoint {
            slot: "placement".into(),
            port: p.into(),
            label: format!("head.{p}"),
        };
        let r = Recipe {
            schema: Schema::Assembly,
            links: vec![Binding {
                from: endpoint("out"),
                to: endpoint("in"),
                frame: "base".into(),
                sample_ns: 25,
                delay_ns: 100,
                negated: true,
            }],
            source: Stimulus::parse("5 2 0.2 1 0.001", "evidence/bench/load.csv").unwrap(),
        };
        assert_eq!(
            serde_json::from_slice::<Recipe>(&r.write().unwrap()).unwrap(),
            r
        );
        assert!(path("../../assembly").is_err());
        assert_eq!(path("test-1").unwrap(), "experiments/test-1.coupled.json");
    }
}
