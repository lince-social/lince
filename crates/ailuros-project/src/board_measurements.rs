//! Board measurements for the assembly (05). The future PCB member path is the design key
//! even before layout. Coordinates are millimetres in the board-top frame, x right, y up.
//! A physical height belongs to one footprint UUID and the part fitted there.

use std::collections::BTreeMap;

use lince_ailuros_package::{PackagePath, manifest::Role};
use serde::{Deserialize, Serialize};

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

pub const PATH: &str = "assembly/board-measurements.json";
const SCHEMA: &str = "ailuros.board-measurements/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub min_mm: [f64; 3],
    pub max_mm: [f64; 3],
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Height {
    pub footprint: String,
    pub value: Option<String>,
    pub mm: f64,
    /// Optional measured footprint-local [minimum, maximum], viewed from the board top
    /// with the footprint rotation removed. A side change invalidates these bounds.
    pub bounds_mm: Option<[[f64; 2]; 2]>,
    pub mirrored: bool,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurements {
    schema: String,
    pub envelopes: BTreeMap<String, Envelope>,
    pub heights: BTreeMap<String, BTreeMap<String, Height>>,
}

fn bad(why: impl std::fmt::Display) -> Error {
    Error::Refused(format!("{PATH}: {why}"))
}

impl Measurements {
    pub fn read(bytes: Option<&[u8]>) -> Result<Self, Error> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                schema: SCHEMA.into(),
                envelopes: BTreeMap::new(),
                heights: BTreeMap::new(),
            });
        };
        let record: Self = serde_json::from_slice(bytes).map_err(bad)?;
        record.check()?;
        Ok(record)
    }

    fn check(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(bad(format!("expected {SCHEMA}, found {}", self.schema)));
        }
        for key in self.envelopes.keys().chain(self.heights.keys()) {
            if PackagePath::new(key).is_err()
                || !key.starts_with("electronics/")
                || !key.ends_with(".kicad_pcb")
                || key.ends_with("/.kicad_pcb")
            {
                return Err(bad(format!(
                    "expected electronics/<name>.kicad_pcb, found {key:?}"
                )));
            }
        }
        let named = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
        for (board, envelope) in &self.envelopes {
            if !named(&envelope.source) {
                return Err(bad(format!("name the measurement source for {board}")));
            }
            for k in 0..3 {
                let (lo, hi) = (envelope.min_mm[k], envelope.max_mm[k]);
                if !(lo >= -100_000. && lo < hi && hi <= 100_000.) {
                    return Err(bad(format!(
                        "{board} needs increasing bounds within ±100000 mm on each axis"
                    )));
                }
            }
        }
        for (board, heights) in &self.heights {
            for (uuid, h) in heights {
                if let Some([lo, hi]) = h.bounds_mm
                    && (0..2).any(|i| !(lo[i] >= -100_000. && lo[i] < hi[i] && hi[i] <= 100_000.))
                {
                    return Err(bad(format!(
                        "{board} footprint {uuid} needs increasing x and y bounds within ±100000 mm"
                    )));
                }
                if !named(uuid)
                    || !named(&h.source)
                    || !named(&h.footprint)
                    || !(h.mm > 0. && h.mm <= 100_000.)
                {
                    return Err(bad(format!(
                        "{board} footprint {uuid} needs a positive height in mm and its source"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.check()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(bad)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

pub(crate) struct MeasurementSource;

impl SourceHandler for MeasurementSource {
    fn family(&self) -> &'static Family {
        &Family {
            id: "assembly-board-measurements",
            directory: "assembly/",
            extensions: &["/board-measurements.json"],
            role: Role::Source,
            operations: &["read", "measure-board"],
        }
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path != PATH {
            return Err(bad(format!("unexpected location {path}")));
        }
        Measurements::read(Some(bytes)).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(bad("select the board measurements file"));
        }
        self.validate(PATH, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Assembly,
                key.clone(),
            )?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match self.validate(PATH, bytes) {
            Ok(_) => Support::Writable,
            Err(e) => Support::read_only(e.to_string()),
        }
    }
}
