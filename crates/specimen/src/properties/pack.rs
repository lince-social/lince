//! Versioned offline evidence. Conditions use Kelvin and pressure in Pa. A
//! choice copies the accepted evidence so importing a new pack cannot retarget it.
use super::elastic::Stiffness;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub material: String,
    pub source: String,
    pub source_revision: String,
    pub license: String,
    pub retrieved: String,
    pub method: String,
    pub kelvin: [f64; 2],
    pub pressure_pa: [f64; 2],
    pub value: Property,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Property {
    Density {
        value: f64,
        unit: String,
    },
    Conductivity {
        value: f64,
        unit: String,
    },
    Elastic {
        engineering: [[f64; 6]; 6],
        unit: String,
        axes: [[f64; 3]; 3],
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Density,
    Conductivity,
    Elastic,
}
impl Property {
    fn kind(&self) -> Kind {
        match self {
            Self::Density { .. } => Kind::Density,
            Self::Conductivity { .. } => Kind::Conductivity,
            Self::Elastic { .. } => Kind::Elastic,
        }
    }
    pub fn si(&self) -> Result<Vec<f64>> {
        let v = match self {
            Self::Density { value, unit } => {
                value
                    * match unit.as_str() {
                        "kg/m3" => 1.,
                        "g/cm3" => 1000.,
                        _ => return Err("incompatible density unit".into()),
                    }
            }
            Self::Conductivity { value, unit } => {
                value
                    * match unit.as_str() {
                        "W/(m K)" => 1.,
                        "W/(cm K)" => 100.,
                        _ => return Err("incompatible conductivity unit".into()),
                    }
            }
            Self::Elastic {
                engineering,
                unit,
                axes,
            } => {
                return Ok(Stiffness::engineering(*engineering, unit)?
                    .rotate(*axes)?
                    .kelvin_pa()
                    .into_iter()
                    .flatten()
                    .collect());
            }
        };
        if v.is_finite() && v > 0. {
            Ok(vec![v])
        } else {
            Err("nonpositive or nonfinite material property".into())
        }
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    schema: u16,
    pub revision: String,
    entries: Vec<Candidate>,
}
#[derive(Debug)]
pub enum Resolution<'a> {
    Incomplete,
    OutOfDomain(Vec<(&'a Candidate, String)>),
    Supported(&'a Candidate),
    Conflict(Vec<&'a Candidate>),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub pack_revision: String,
    pub evidence: Candidate,
    pub kelvin: f64,
    pub pressure_pa: f64,
}
impl Pack {
    pub fn import(data: &[u8]) -> Result<Self> {
        if data.len() > 1024 * 1024 {
            return Err("offline pack exceeds 1 MiB".into());
        }
        let p: Self = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        let mut ids = BTreeSet::new();
        if p.schema != 1 || p.revision.is_empty() || p.entries.len() > 4096 {
            return Err("unsupported evidence header".into());
        }
        for c in &p.entries {
            if [
                &c.id,
                &c.material,
                &c.source,
                &c.source_revision,
                &c.license,
                &c.retrieved,
                &c.method,
            ]
            .iter()
            .any(|s| s.trim().is_empty())
                || !ids.insert(&c.id)
            {
                return Err("ambiguous or unprovenanced candidate".into());
            }
            for bounds in [c.kelvin, c.pressure_pa] {
                if bounds.iter().any(|x| !x.is_finite() || *x < 0.) || bounds[0] > bounds[1] {
                    return Err("invalid applicability interval".into());
                }
            }
        }
        Ok(p)
    }
    pub fn inspect(&self) -> &[Candidate] {
        &self.entries
    }
    pub fn resolve(&self, material: &str, kind: Kind, t: f64, p: f64) -> Resolution<'_> {
        let mut ok = Vec::new();
        let mut rejected = Vec::new();
        for c in self
            .entries
            .iter()
            .filter(|c| c.material == material && c.value.kind() == kind)
        {
            if !(c.kelvin[0]..=c.kelvin[1]).contains(&t)
                || !(c.pressure_pa[0]..=c.pressure_pa[1]).contains(&p)
            {
                rejected.push((c, "outside evidence conditions".into()));
            } else if let Err(reason) = c.value.si() {
                rejected.push((c, reason))
            } else {
                ok.push(c)
            }
        }
        match ok.as_slice() {
            [] if rejected.is_empty() => Resolution::Incomplete,
            [] => Resolution::OutOfDomain(rejected),
            [one] => Resolution::Supported(one),
            [one, others @ ..] if others.iter().all(|o| o.value.si() == one.value.si()) => {
                Resolution::Supported(one)
            }
            _ => Resolution::Conflict(ok),
        }
    }
    pub fn choose(&self, revision: &str, id: &str, t: f64, p: f64) -> Result<Choice> {
        let c = self
            .entries
            .iter()
            .find(|c| c.id == id)
            .ok_or("missing candidate")?;
        if self.revision != revision
            || !(c.kelvin[0]..=c.kelvin[1]).contains(&t)
            || !(c.pressure_pa[0]..=c.pressure_pa[1]).contains(&p)
        {
            return Err("stale or inapplicable candidate".into());
        }
        c.value.si()?;
        Ok(Choice {
            pack_revision: revision.into(),
            evidence: c.clone(),
            kelvin: t,
            pressure_pa: p,
        })
    }
}
