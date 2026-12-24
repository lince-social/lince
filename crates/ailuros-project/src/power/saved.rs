use serde::{Deserialize, Serialize};

use super::{Consumer, Estimate, PathGraph, Segment};
use crate::objects::ObjectRef;
use crate::session::Session;
use crate::{Error, RevisionId};

pub const DIRECTORY: &str = "bench/paths/";
pub const SUFFIX: &str = ".trace.json";
pub const SCHEMA: &str = "lince.traced-path/1";
pub const PRODUCER: &str = "lince-ailuros-project power::route";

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPath {
    schema: String,
    pub load: String,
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

    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Refused(format!("a traced path cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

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

    pub fn load_at(&self) -> Result<ObjectRef, Error> {
        ObjectRef::from_text(&self.load_at)
    }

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
