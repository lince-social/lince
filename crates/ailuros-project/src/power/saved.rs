//! Traced supply and return paths kept in the project (Ailuros 12, **Trace supply and return**),
//! for 13 to select as an experiment's physical parasitics ([`traced`]).
//!
//! Each closed round trip is kept as `bench/paths/<load>.trace.json`, a **derived** member made
//! from `bench/power.json`, `bench/layout.json` and `bench/contacts.csv` by [`PRODUCER`]: changing
//! any of them makes it stale, never silently current. Every segment keeps its own location, its
//! own resistance, its basis and the revision its resistance was stated at. A round trip that does
//! not close is not kept, so the last closed one stays readable beside the open one.

use serde::{Deserialize, Serialize};

use super::{Consumer, Estimate, PathGraph, Segment};
use crate::objects::ObjectRef;
use crate::session::Session;
use crate::{Error, RevisionId};

/// Where traced paths are kept.
pub const DIRECTORY: &str = "bench/paths/";
/// How a kept path's name ends; no source family claims it, so a load named `power` or
/// `layout` is kept as a path too.
pub const SUFFIX: &str = ".trace.json";
/// The schema of a kept path.
pub const SCHEMA: &str = "lince.traced-path/1";
/// What makes a kept path.
pub const PRODUCER: &str = "lince-ailuros-project power::route";
/// The members a kept path is made from.
pub const INPUTS: [&str; 3] = [
    super::record::PATH,
    "bench/layout.json",
    "bench/contacts.csv",
];

/// The package path `load`'s traced path is kept at. Refused for a part name that is not one
/// path component of letters, digits, `-`, `_` and `+`.
pub fn path(load: &str) -> Result<String, Error> {
    let fine = !load.is_empty()
        && load.len() <= 64
        && load
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'));
    if !fine {
        return Err(Error::Refused(format!(
            "{load:?} cannot name a kept path: use letters, digits, -, _ and + only"
        )));
    }
    Ok(format!("{DIRECTORY}{load}{SUFFIX}"))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    at: String,
    ohms: f64,
    basis: String,
    revision: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeptConsumer {
    at: String,
    amps: f64,
    #[serde(default)]
    min_volts: Option<f64>,
}

/// One kept path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPath {
    schema: String,
    /// The traced load's part.
    pub load: String,
    /// The traced load's consumer, as [`ObjectRef::to_text`] writes it.
    load_at: String,
    source_volts: f64,
    supply: Vec<Kept>,
    returns: Vec<Kept>,
    consumers: Vec<KeptConsumer>,
}

fn basis(label: &str) -> Result<Estimate, Error> {
    match label {
        "measured" => Ok(Estimate::Measured),
        "routed" => Ok(Estimate::Routed),
        "estimated" => Ok(Estimate::Estimated),
        other => Err(Error::Refused(format!("{other:?} is no basis of a resistance"))),
    }
}

impl SavedPath {
    /// `graph`, traced from `load` standing at `load_at`. Refused when the round trip is open.
    pub fn of(load: &str, load_at: &ObjectRef, graph: &PathGraph) -> Result<SavedPath, Error> {
        if graph.supply.is_empty() || graph.returns.is_empty() {
            return Err(Error::Refused(format!(
                "the round trip of {load} does not close, so it is not kept"
            )));
        }
        let side = |ats: &[ObjectRef]| -> Result<Vec<Kept>, Error> {
            ats.iter()
                .map(|at| {
                    let s = graph
                        .segments
                        .get(at)
                        .ok_or_else(|| Error::Unresolved(at.clone()))?;
                    Ok(Kept {
                        at: s.at.to_text(),
                        ohms: s.ohms,
                        basis: s.source.label().to_owned(),
                        revision: s.revision.0.clone(),
                    })
                })
                .collect()
        };
        Ok(SavedPath {
            schema: SCHEMA.to_owned(),
            load: load.to_owned(),
            load_at: load_at.to_text(),
            source_volts: graph.source_volts,
            supply: side(&graph.supply)?,
            returns: side(&graph.returns)?,
            consumers: graph
                .consumers
                .values()
                .map(|c| KeptConsumer {
                    at: c.at.to_text(),
                    amps: c.amps,
                    min_volts: c.min_volts,
                })
                .collect(),
        })
    }

    /// Its bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Refused(format!("a traced path cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// A kept path read back.
    pub fn read(bytes: &[u8]) -> Result<SavedPath, Error> {
        let kept: SavedPath = serde_json::from_slice(bytes)
            .map_err(|e| Error::Refused(format!("a traced path does not read: {e}")))?;
        if kept.schema != SCHEMA {
            return Err(Error::Refused(format!(
                "a traced path declares {:?}; this build reads {SCHEMA}",
                kept.schema
            )));
        }
        kept.graph()?;
        Ok(kept)
    }

    /// The traced load's consumer.
    pub fn load_at(&self) -> Result<ObjectRef, Error> {
        ObjectRef::from_text(&self.load_at)
    }

    /// The path again, each segment with its own revision.
    pub fn graph(&self) -> Result<PathGraph, Error> {
        let segment = |k: &Kept| -> Result<Segment, Error> {
            Ok(Segment {
                at: ObjectRef::from_text(&k.at)?,
                revision: RevisionId(k.revision.clone()),
                ohms: k.ohms,
                source: basis(&k.basis)?,
            })
        };
        let mut graph = PathGraph::new(self.source_volts);
        for k in &self.supply {
            graph.push_supply(segment(k)?);
        }
        for k in &self.returns {
            graph.push_return(segment(k)?);
        }
        for c in &self.consumers {
            graph.push_consumer(Consumer {
                at: ObjectRef::from_text(&c.at)?,
                amps: c.amps,
                min_volts: c.min_volts,
            });
        }
        Ok(graph)
    }
}

/// Every traced path `session` keeps, by its package path, each segment with its own revision.
/// A member that does not read as one is left out.
pub fn traced(session: &Session) -> Vec<(String, PathGraph)> {
    session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with(DIRECTORY) && path.ends_with(SUFFIX))
        .filter_map(|(path, staged)| {
            let graph = SavedPath::read(&staged.bytes).ok()?.graph().ok()?;
            Some((path.clone(), graph))
        })
        .collect()
}
