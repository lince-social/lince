use std::collections::BTreeMap;

use lince_ailuros_package::manifest::Role;
use lince_ecad::prototype::{Cable, Conductor};
use serde::{Deserialize, Serialize};

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

pub const PATH: &str = "bench/cables.json";
pub const SCHEMA: &str = "ailuros.cables/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authored {
    pub ends: [String; 2],
    pub cable: Cable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub cable: String,
    pub serial: String,
    pub leg: [String; 2],
    pub ohms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Through {
    pub signal: String,
    pub exit: u32,
    pub terminals: [[String; 3]; 2],
    pub jumper: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub slot: String,
    pub design: String,
    pub conductors: BTreeMap<String, Through>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cables {
    pub schema: String,
    #[serde(default)]
    pub cables: BTreeMap<String, Authored>,
    #[serde(default)]
    pub observations: Vec<Observation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub routes: BTreeMap<String, Route>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Harness {
    pub id: String,
    pub ends: [String; 2],
    pub length_m: f64,
    pub conductors: usize,
    pub shield: bool,
}

fn refuse(why: impl Into<String>) -> Error {
    Error::Refused(format!("{PATH}: {}", why.into()))
}

impl Cables {
    pub fn new() -> Cables {
        Cables {
            schema: SCHEMA.to_owned(),
            ..Cables::default()
        }
    }

    pub fn read(bytes: Option<&[u8]>) -> Result<Cables, Error> {
        let Some(bytes) = bytes else {
            return Ok(Cables::new());
        };
        let cables: Cables =
            serde_json::from_slice(bytes).map_err(|e| refuse(format!("does not read: {e}")))?;
        cables.check()?;
        Ok(cables)
    }

    fn check(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(refuse(format!("schema {} is not {SCHEMA}", self.schema)));
        }
        for (id, authored) in &self.cables {
            if id.trim().is_empty() || authored.ends.iter().any(|e| e.trim().is_empty()) {
                return Err(refuse(format!("cable {id:?} has an unnamed id or end")));
            }
            authored
                .cable
                .validate()
                .map_err(|why| refuse(format!("cable {id}: {why}")))?;
        }
        let mut used = std::collections::BTreeSet::new();
        for (id, route) in &self.routes {
            let Some(source) = self.cables.get(id) else {
                return Err(refuse(format!("no cable {id} for its adapter route")));
            };
            if route.slot.trim().is_empty() || route.design.trim().is_empty()
                || route.conductors.keys().ne(source.cable.cavities.keys())
            {
                return Err(refuse(format!("{id} needs one routed conductor per cavity and an adapter")));
            }
            let mut exits = std::collections::BTreeSet::new();
            for (cavity, leg) in &route.conductors {
                if leg.signal.trim().is_empty() || leg.exit == 0 || !exits.insert(leg.exit)
                    || leg.jumper == 0 || !used.insert(leg.jumper)
                    || leg.terminals.iter().flatten().any(|s| s.trim().is_empty())
                    || leg.terminals[0] == leg.terminals[1]
                    || source.cable.cavities[cavity].splice.is_some()
                {
                    return Err(refuse(format!("review the adapter contact and jumper on {id} cavity {cavity}")));
                }
            }
        }
        for o in &self.observations {
            if !self.cables.contains_key(&o.cable) {
                return Err(refuse(format!("no cable {} is authored", o.cable)));
            }
            if o.serial.trim().is_empty() || o.leg.iter().any(|l| l.trim().is_empty()) {
                return Err(refuse("an observation names no serial or leg"));
            }
            if o.ohms.is_some_and(|r| !(r.is_finite() && r >= 0.)) {
                return Err(refuse(format!("{} reads a negative or unbounded resistance", o.serial)));
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.check()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| refuse(e.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn author(&mut self, id: &str, authored: Authored) -> Result<(), Error> {
        let mut next = self.clone();
        if next.routes.contains_key(id.trim()) && next.cables.get(id.trim()) != Some(&authored) {
            return Err(refuse("Release the cable route before changing the authored conductors."));
        }
        next.cables.insert(id.trim().to_owned(), authored);
        next.check()?;
        *self = next;
        Ok(())
    }

    pub fn observe(&mut self, observation: Observation) -> Result<(), Error> {
        let id = &observation.cable;
        let authored = self.cables.get(id).ok_or_else(|| refuse(format!("no cable {id} is authored")))?;
        let [from, to] = &observation.leg;
        if !authored.cable.continuity_checklist().iter().any(|(a, b)| a == from && b == to) {
            return Err(refuse(format!("{from} → {to} is not a leg on cable {id}")));
        }
        let mut next = self.clone();
        next.observations.push(observation);
        next.check()?;
        *self = next;
        Ok(())
    }
}

pub fn parse_cavities(text: &str) -> Result<BTreeMap<String, Conductor>, Error> {
    let mut out = BTreeMap::new();
    for item in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (cavity, rest) = item
            .split_once(':')
            .ok_or_else(|| refuse(format!("{item:?} is not cavity:from>to")))?;
        let mut words = rest.split_whitespace();
        let ends = words.next().unwrap_or_default();
        let (from, to) = ends
            .split_once('>')
            .ok_or_else(|| refuse(format!("{item:?} has no from>to")))?;
        let (mut splice, mut return_of) = (None, None);
        while let Some(word) = words.next() {
            let value = words
                .next()
                .ok_or_else(|| refuse(format!("{item:?}: {word} names nothing")))?;
            match word {
                "via" => splice = Some(value.to_owned()),
                "return" => return_of = Some(value.to_owned()),
                other => return Err(refuse(format!("{item:?}: {other} is not via or return"))),
            }
        }
        let cavity = cavity.trim().to_owned();
        if out
            .insert(
                cavity.clone(),
                Conductor {
                    from: from.trim().to_owned(),
                    to: to.trim().to_owned(),
                    splice,
                    return_of,
                },
            )
            .is_some()
        {
            return Err(refuse(format!("cavity {cavity} is written twice")));
        }
    }
    Ok(out)
}

pub fn harnesses(cables: &Cables) -> Vec<Harness> {
    cables
        .cables
        .iter()
        .map(|(id, a)| Harness {
            id: id.clone(),
            ends: a.ends.clone(),
            length_m: a.cable.length_nm as f64 / 1e9,
            conductors: a.cable.cavities.len(),
            shield: a.cable.shield,
        })
        .collect()
}

pub fn checklist_text(cables: &Cables, id: &str) -> Result<String, Error> {
    let authored = cables
        .cables
        .get(id)
        .ok_or_else(|| refuse(format!("no cable {id} is authored")))?;
    let legs = authored.cable.continuity_checklist();
    let read = |serial: &str, leg: &(String, String)| {
        cables.observations.iter().rev().find(|o| {
            o.cable == id && o.serial == serial && o.leg[0] == leg.0 && o.leg[1] == leg.1
        })
    };
    let mut serials: Vec<&str> = cables
        .observations
        .iter()
        .filter(|o| o.cable == id)
        .map(|o| o.serial.as_str())
        .collect();
    serials.sort_unstable();
    serials.dedup();
    let mut lines: Vec<String> = legs
        .iter()
        .map(|leg| {
            let each: Vec<String> = serials
                .iter()
                .map(|serial| match read(serial, leg).map(|o| o.ohms) {
                    Some(Some(ohms)) => format!("{serial} {ohms} Ω"),
                    Some(None) => format!("{serial} open"),
                    None => format!("{serial} unmeasured"),
                })
                .collect();
            let said = if each.is_empty() {
                "unmeasured".to_owned()
            } else {
                each.join(", ")
            };
            format!("{} → {}: {said}", leg.0, leg.1)
        })
        .collect();
    for o in cables.observations.iter().filter(|o| o.cable == id) {
        if !legs.iter().any(|l| l.0 == o.leg[0] && l.1 == o.leg[1]) {
            lines.push(format!(
                "{} → {} on {}: kept from an earlier design of this cable",
                o.leg[0], o.leg[1], o.serial
            ));
        }
    }
    Ok(format!(
        "{id} ({} to {}, {} cavities, {} m{}): {}",
        authored.ends[0],
        authored.ends[1],
        authored.cable.cavities.len(),
        authored.cable.length_nm as f64 / 1e9,
        if authored.cable.shield { ", shielded" } else { "" },
        lines.join(" · ")
    ))
}

pub static BENCH_CABLES: Family = Family {
    id: "bench-cables",
    directory: "bench/",
    extensions: &["cables.json"],
    role: Role::Source,
    operations: &["read", "author-cable", "observe-cable"],
};

pub struct BenchCables;

impl SourceHandler for BenchCables {
    fn family(&self) -> &'static Family {
        &BENCH_CABLES
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        Cables::read(Some(bytes)).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(project.clone(), Vec::new(), Discipline::Bench, key.clone())?;
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the cable record resolves itself".to_owned(),
            });
        }
        Cables::read(Some(bytes))?;
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match Cables::read(Some(bytes)) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}
