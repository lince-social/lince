//! Confirmed material cuts (06, 19). Only the bench can supply a cut. A forecast
//! names neither a consumed lot nor a physical product and has no route into this log.
use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_package::manifest::Role;
use lince_specimen::properties::library::{self, Assigned, Library};
use serde::{Deserialize, Serialize};

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::session::Session;
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

pub const PATH: &str = "materials/stock.json";
const SCHEMA: &str = "ailuros.stock/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub at_s: u64,
    pub region: String,
    pub material: Assigned,
    pub part_digest: String,
    pub input: String,
    pub product: String,
    pub offcut: Option<String>,
    pub issued_g: u64,
    pub product_g: u64,
    pub offcut_g: u64,
    pub waste_g: u64,
    pub uncertainty_g: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    schema: String,
    pub cuts: Vec<Cut>,
}

fn refuse(why: impl std::fmt::Display) -> Error {
    Error::Refused(format!("{PATH} · {why}"))
}

impl Record {
    pub fn read(bytes: Option<&[u8]>) -> Result<Self, Error> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                schema: SCHEMA.into(),
                cuts: Vec::new(),
            });
        };
        let record: Self = serde_json::from_slice(bytes).map_err(refuse)?;
        record.check()?;
        Ok(record)
    }

    /// A whole input becomes one product, an optional reusable lot and explicit
    /// waste. Only offcuts may re-enter, exactly once with their original identity.
    fn check(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(refuse("unsupported stock schema"));
        }
        let mut names = BTreeSet::<&str>::new();
        let mut remaining = BTreeMap::<&str, &Cut>::new();
        let mut at = 0;
        for cut in &self.cuts {
            if cut.at_s < at || cut.at_s == u64::MAX {
                return Err(refuse("record cuts in time order"));
            }
            at = cut.at_s;
            if !library::valid_assignment(&cut.region)
                || cut.part_digest.len() != 64
                || !cut.part_digest.bytes().all(|b| b.is_ascii_hexdigit())
                || Assigned::parse(&cut.material.identity()).as_ref().ok() != Some(&cut.material)
            {
                return Err(refuse("a cut needs its part and material revision"));
            }
            for name in [&cut.input, &cut.product]
                .into_iter()
                .chain(cut.offcut.iter())
            {
                if name.trim().is_empty()
                    || name.trim() != name
                    || name.chars().any(char::is_control)
                {
                    return Err(refuse("name every input, product and recovered lot"));
                }
            }
            let total = cut
                .product_g
                .checked_add(cut.offcut_g)
                .and_then(|g| g.checked_add(cut.waste_g));
            if cut.product_g == 0
                || total != Some(cut.issued_g)
                || (cut.offcut_g > 0) != cut.offcut.is_some()
                || cut.uncertainty_g > cut.issued_g
            {
                return Err(refuse(
                    "issued grams must equal product + named offcut + waste",
                ));
            }
            if let Some(parent) = remaining.remove(cut.input.as_str()) {
                let lower = (u128::from(parent.uncertainty_g) * u128::from(parent.offcut_g))
                    .div_ceil(u128::from(parent.issued_g));
                if parent.material != cut.material
                    || parent.offcut_g != cut.issued_g
                    || u128::from(cut.uncertainty_g) < lower
                {
                    return Err(refuse(format!(
                        "retain the offcut revision, {} g and uncertainty of at least {lower} g",
                        parent.offcut_g
                    )));
                }
            } else if !names.insert(&cut.input) {
                return Err(refuse(format!("{} has already been used", cut.input)));
            }
            if !names.insert(&cut.product) {
                return Err(refuse("give the product a new lot identity"));
            }
            if let Some(name) = &cut.offcut {
                if !names.insert(name) {
                    return Err(refuse("give the offcut a new lot identity"));
                }
                remaining.insert(name, cut);
            }
        }
        Ok(())
    }

    pub fn with_cut(session: &Session, cut: Cut) -> Result<Self, Error> {
        let mut record = Self::read(session.bytes_of(PATH))?;
        let library = Library::read_or_empty(session.bytes_of(library::PATH)).map_err(refuse)?;
        let part = cut.region.split('#').next().unwrap_or("");
        if library.assigned(&cut.region) != Some(&cut.material)
            || session
                .sources()
                .get(part)
                .is_none_or(|s| s.digest != cut.part_digest)
        {
            return Err(refuse("the part or material changed. Review the cut again"));
        }
        record.cuts.push(cut);
        record.check()?;
        Ok(record)
    }

    pub(crate) fn write(&self) -> Result<Vec<u8>, Error> {
        serde_json::to_vec_pretty(self).map_err(refuse)
    }
}

pub(crate) struct StockSource;

impl SourceHandler for StockSource {
    fn family(&self) -> &'static Family {
        &Family {
            id: "material-stock",
            directory: "materials/",
            extensions: &["/stock.json"],
            role: Role::Source,
            operations: &["read", "confirm-cut"],
        }
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path != PATH {
            return Err(refuse("unexpected stock path"));
        }
        Record::read(Some(bytes)).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(refuse("select the stock record itself"));
        }
        self.validate(PATH, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Materials,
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
            Ok(()) => Support::Writable,
            Err(e) => Support::read_only(e.to_string()),
        }
    }
}
