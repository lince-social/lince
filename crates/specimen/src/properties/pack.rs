//! Versioned offline evidence. Conditions use Kelvin and pressure in Pa. A
//! choice copies the accepted evidence so importing a new pack cannot retarget it.
//!
//! [`Property::Conductivity`] describes heat flow, in W/(m K). Electrical conduction is a separate
//! kind: [`Property::ElectricalConductivity`] in S/m and [`Property::Resistivity`] in Ω·m, so a
//! thermal value can never be mistaken for an electrical one. For a uniform isotropic conductor at
//! DC, [`resistivity_ohm_m`] gives ρ = 1/σ and [`resistance_ohm`] gives R = ρL/A; an insulator, a
//! tensor or a frequency-dependent response needs a model of its own and is refused here.
//!
//! A pack may also state, per material, the [`Grade`] and lot its rows were supplied as
//! (`grades`), and per row whether the value was `measured` on that lot or is an `estimated`
//! typical value (`basis`; absent, an estimate). Both are optional, so a pack written before them
//! reads and saves exactly as before.
use super::elastic::Stiffness;
use super::grade::Grade;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    /// Nominal data with undocumented conditions is inspectable only.
    #[serde(default)]
    pub conditions_unknown: bool,
    /// The absolute uncertainty of `value`, in the same unit. Absent in a pack that states none,
    /// which is why such a row cannot be imported as an accepted property (Ailuros 06).
    #[serde(default)]
    pub uncertainty: Option<f64>,
    /// `measured` when the supplier measured this value on the lot, `estimated` for a typical
    /// value; absent, an estimate. A supplier's row is never an assumption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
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
    /// Electrical conductivity σ, in S/m or MS/m. Never W/(m K).
    ElectricalConductivity {
        value: f64,
        unit: String,
    },
    /// Electrical resistivity ρ, in Ω·m or µΩ·cm.
    Resistivity {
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
    ElectricalConductivity,
    Resistivity,
    Elastic,
}
impl Property {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Density { .. } => Kind::Density,
            Self::Conductivity { .. } => Kind::Conductivity,
            Self::ElectricalConductivity { .. } => Kind::ElectricalConductivity,
            Self::Resistivity { .. } => Kind::Resistivity,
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
            Self::ElectricalConductivity { value, unit } => {
                value
                    * match unit.as_str() {
                        "S/m" => 1.,
                        "MS/m" => 1e6,
                        _ => return Err("incompatible electrical conductivity unit".into()),
                    }
            }
            Self::Resistivity { value, unit } => {
                value
                    * match unit.as_str() {
                        "ohm m" | "Ω·m" => 1.,
                        "uohm cm" | "µΩ·cm" | "μΩ·cm" => 1e-8,
                        _ => return Err("incompatible resistivity unit".into()),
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
    /// The grade and lot each material's rows were supplied as, by material.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    grades: BTreeMap<String, Grade>,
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
            if let Some(basis) = &c.basis
                && !["measured", "estimated"].contains(&basis.as_str())
            {
                return Err(format!(
                    "{}: a supplier's row is measured or estimated, not {basis}",
                    c.id
                ));
            }
        }
        for (material, grade) in &p.grades {
            if !p.entries.iter().any(|c| &c.material == material) {
                return Err(format!("the pack states a grade for {material}, which has no row"));
            }
            grade
                .validate()
                .map_err(|why| format!("the grade of {material}: {why}"))?;
        }
        Ok(p)
    }
    pub fn inspect(&self) -> &[Candidate] {
        &self.entries
    }
    /// The grade and lot `material`'s rows were supplied as, when the pack states one.
    pub fn grade(&self, material: &str) -> Option<&Grade> {
        self.grades.get(material)
    }
    pub fn resolve(&self, material: &str, kind: Kind, t: f64, p: f64) -> Resolution<'_> {
        let mut ok = Vec::new();
        let mut rejected = Vec::new();
        for c in self
            .entries
            .iter()
            .filter(|c| c.material == material && c.value.kind() == kind)
        {
            if c.conditions_unknown {
                rejected.push((c, "source does not specify conditions".into()));
            } else if !(c.kelvin[0]..=c.kelvin[1]).contains(&t)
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
        if c.conditions_unknown
            || self.revision != revision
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

/// The conductivity in S/m behind an accepted electrical property. A thermal conductivity is
/// refused: W/(m K) is not an electrical unit, however close the words are.
pub fn electrical_conductivity_s_per_m(p: &Property) -> Result<f64> {
    match p {
        Property::ElectricalConductivity { .. } => Ok(p.si()?[0]),
        Property::Resistivity { .. } => {
            let rho = p.si()?[0];
            if !rho.is_finite() || rho <= 0. {
                return Err("resistivity must be positive and finite to invert".into());
            }
            Ok(1. / rho)
        }
        Property::Conductivity { .. } => Err(
            "a thermal conductivity in W/(m K) is not an electrical property: supply S/m or Ω·m"
                .into(),
        ),
        _ => Err("this property is not an electrical conduction property".into()),
    }
}

/// ρ = 1/σ for a uniform isotropic conductor at DC, Ω·m. Zero or invalid conductivity is refused:
/// an insulator is a model of its own, not an infinite resistivity.
pub fn resistivity_ohm_m(conductivity_s_per_m: f64) -> Result<f64> {
    if !conductivity_s_per_m.is_finite() || conductivity_s_per_m <= 0. {
        return Err(format!(
            "conductivity {conductivity_s_per_m} S/m is not a conductor at DC"
        ));
    }
    let rho = 1. / conductivity_s_per_m;
    if !rho.is_finite() || rho <= 0. {
        return Err("resistivity outside the numerical range".into());
    }
    Ok(rho)
}

/// R = ρL/A for a uniform isotropic conductor at DC, ohms, from the conductivity in S/m, the
/// length in metres and the cross-section in m².
pub fn resistance_ohm(conductivity_s_per_m: f64, length_m: f64, area_m2: f64) -> Result<f64> {
    let rho = resistivity_ohm_m(conductivity_s_per_m)?;
    if ![length_m, area_m2].iter().all(|v| v.is_finite() && *v > 0.) {
        return Err(format!(
            "a conductor of {length_m} m and {area_m2} m² has no DC resistance"
        ));
    }
    let r = rho * length_m / area_m2;
    if !r.is_finite() || r <= 0. {
        return Err("resistance outside the numerical range".into());
    }
    Ok(r)
}

/// A portable offline decision, including the exact candidate set from which it was selected.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    schema: u16,
    pack: Pack,
    selection: Option<Selection>,
}
#[derive(Serialize, Deserialize)]
struct Selection {
    revision: String,
    id: String,
    kelvin: f64,
    pressure_pa: f64,
}
pub fn save(pack: &Pack, choice: Option<&Choice>) -> Result<Vec<u8>> {
    let selection = choice
        .map(|c| -> Result<Selection> {
            let accepted =
                pack.choose(&c.pack_revision, &c.evidence.id, c.kelvin, c.pressure_pa)?;
            if serde_json::to_value(&accepted.evidence).map_err(|e| e.to_string())?
                != serde_json::to_value(&c.evidence).map_err(|e| e.to_string())?
            {
                return Err("evidence changed at accepted revision".into());
            }
            Ok(Selection {
                revision: c.pack_revision.clone(),
                id: c.evidence.id.clone(),
                kelvin: c.kelvin,
                pressure_pa: c.pressure_pa,
            })
        })
        .transpose()?;
    let bytes =
        serde_json::to_vec(&serde_json::json!({"schema":1,"pack":pack,"selection":selection}))
            .map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("decision exceeds 1 MiB".into());
    }
    Ok(bytes)
}
pub fn open(data: &[u8]) -> Result<(Pack, Option<Choice>)> {
    if data.len() > 1024 * 1024 {
        return Err("evidence exceeds 1 MiB".into());
    }
    if let Ok(pack) = Pack::import(data) {
        return Ok((pack, None));
    }
    let d: Decision = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    if d.schema != 1 {
        return Err("unknown decision schema".into());
    }
    let pack = Pack::import(&serde_json::to_vec(&d.pack).map_err(|e| e.to_string())?)?;
    let choice = d
        .selection
        .map(|s| pack.choose(&s.revision, &s.id, s.kelvin, s.pressure_pa))
        .transpose()?;
    Ok((pack, choice))
}
