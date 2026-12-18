//! The project's materials and their assignments (Ailuros 06, "Start a **Material** from a
//! supplier property, a measurement or a specimen. Assign a revision to a region from 04. Enter
//! units, valid temperature range and uncertainty before accepting a value. Show the effect of a
//! substitute on the selected part and offer to keep the old assignment.").
//!
//! - **One document.** `materials/library.json`, schema [`SCHEMA`]: every material by id, each
//!   with its immutable revisions in the `lince.material/1` encoding
//!   ([`MaterialRevision::to_json`]), and every region's assignment of one revision. A
//!   no-op read and write is byte-identical.
//! - **Started from evidence.** [`Change::Start`] takes a first revision whose every property has
//!   its unit, valid temperature range and uncertainty ([`Property::validate`]) and names its
//!   source: a supplier's reference, a measurement or a specimen run ([`Source`]).
//! - **A region from 04.** A region is a part's feature history, `mechanical/<part>.json`.
//!   [`Change::Assign`] pins one revision of one material to it; an assignment never names a
//!   revision the document does not hold.
//! - **A substitute is shown before it is taken.** [`effect`] states what replacing the assigned
//!   revision does to the selected part: its mass from the part's volume and each property, old
//!   and new, at the operating temperature, or why one is unavailable. Nothing changes until the
//!   assignment is accepted; keeping the old one is the default.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::material::{self, Answer, MaterialRevision, Property, Source, query, to_si};
use crate::Result;

/// The versioned encoding of the project's material document.
pub const SCHEMA: &str = "ailuros.materials/1";

/// Where the document lives in a project.
pub const PATH: &str = "materials/library.json";

/// The largest document read.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// The revision of one material assigned to a region.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assigned {
    pub material: String,
    pub revision: String,
}

impl Assigned {
    /// `<material>@<revision>`, as [`MaterialRevision::identity`] spells it.
    pub fn identity(&self) -> String {
        format!("{}@{}", self.material, self.revision)
    }

    /// Reads `<material>@<revision>`.
    pub fn parse(text: &str) -> Result<Assigned> {
        let text = text.trim();
        let (material, revision) = text.split_once('@').ok_or_else(|| {
            format!("{text:?} names no revision: write <material>@<revision>, such as pa12@1")
        })?;
        if !valid_id(material) || revision.trim().is_empty() {
            return Err(format!(
                "{text:?} is no <material>@<revision>: the material is lower-case letters, \
                 digits and dashes"
            ));
        }
        Ok(Assigned {
            material: material.to_owned(),
            revision: revision.trim().to_owned(),
        })
    }
}

/// A change to the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A new material with its first revision.
    Start(MaterialRevision),
    /// A region assigned one revision of one material, replacing any it had.
    Assign { region: String, assigned: Assigned },
    /// A region's assignment removed.
    Unassign { region: String },
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Start(m) => write!(
                f,
                "start the material {} with {} propert(ies)",
                m.identity(),
                m.properties.len()
            ),
            Change::Assign { region, assigned } => {
                write!(f, "assign {} to {region}", assigned.identity())
            }
            Change::Unassign { region } => write!(f, "remove the material of {region}"),
        }
    }
}

/// The project's materials and assignments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    /// Each material's revisions, in the order they were added.
    pub materials: BTreeMap<String, Vec<MaterialRevision>>,
    /// Each region's assigned revision.
    pub assignments: BTreeMap<String, Assigned>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema: String,
    materials: BTreeMap<String, Vec<serde_json::Value>>,
    assignments: BTreeMap<String, Assigned>,
}

/// Whether `id` may name a material: 1 to 64 lower-case letters, digits and dashes, not starting
/// with a dash.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `region` is a region from 04: a part's feature history, `mechanical/<part>.json`.
pub fn valid_region(region: &str) -> bool {
    region
        .strip_prefix("mechanical/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|part| valid_id(part))
}

/// Refuses a source that names no evidence.
fn check_source(name: &str, source: &Source) -> Result<()> {
    if source.evidence().trim().is_empty() {
        return Err(format!(
            "{name}: a {} value names its evidence (the supplier's reference, the measurement or \
             the specimen run)",
            source.word()
        ));
    }
    Ok(())
}

impl Library {
    /// The document as `bytes` hold it, or an empty one when the project has none.
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Library> {
        bytes.map_or_else(|| Ok(Library::default()), Library::read)
    }

    /// Reads the document. A wrong schema, an unknown field, a revision filed under another id, a
    /// repeated revision or an assignment of a revision it does not hold is refused by name.
    pub fn read(bytes: &[u8]) -> Result<Library> {
        if bytes.len() > MAX_BYTES {
            return Err(format!("{PATH} exceeds {MAX_BYTES} bytes"));
        }
        let wire: Wire =
            serde_json::from_slice(bytes).map_err(|e| format!("{PATH} does not read: {e}"))?;
        if wire.schema != SCHEMA {
            return Err(format!("{PATH}: expected schema {SCHEMA}, found {}", wire.schema));
        }
        let mut library = Library::default();
        for (id, revisions) in wire.materials {
            if !valid_id(&id) || revisions.is_empty() {
                return Err(format!("{PATH}: {id:?} is no material with a revision"));
            }
            let mut seen = BTreeSet::new();
            let mut read = Vec::new();
            for value in revisions {
                let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
                let m = material::from_json(&bytes).map_err(|e| format!("{PATH}: {id}: {e}"))?;
                if m.id != id {
                    return Err(format!("{PATH}: {} is filed under {id}", m.identity()));
                }
                if !seen.insert(m.revision.clone()) {
                    return Err(format!("{PATH}: {} appears twice", m.identity()));
                }
                read.push(m);
            }
            library.materials.insert(id, read);
        }
        for (region, assigned) in wire.assignments {
            if !valid_region(&region) {
                return Err(format!("{PATH}: {region:?} is no region from 04"));
            }
            if library.revision(&assigned).is_none() {
                return Err(format!(
                    "{PATH}: {region} is assigned {}, which the document does not hold",
                    assigned.identity()
                ));
            }
            library.assignments.insert(region, assigned);
        }
        Ok(library)
    }

    /// The document's bytes: pretty JSON with a closing newline.
    pub fn write(&self) -> Vec<u8> {
        let wire = Wire {
            schema: SCHEMA.to_owned(),
            materials: self
                .materials
                .iter()
                .map(|(id, revisions)| {
                    let values = revisions
                        .iter()
                        .filter_map(|m| serde_json::from_slice(&m.to_json()).ok())
                        .collect();
                    (id.clone(), values)
                })
                .collect(),
            assignments: self.assignments.clone(),
        };
        let mut out = serde_json::to_vec_pretty(&wire).unwrap_or_default();
        out.push(b'\n');
        out
    }

    /// The revision `assigned` names, if the document holds it.
    pub fn revision(&self, assigned: &Assigned) -> Option<&MaterialRevision> {
        self.materials
            .get(&assigned.material)?
            .iter()
            .find(|m| m.revision == assigned.revision)
    }

    /// The revision assigned to `region`, if any.
    pub fn assigned(&self, region: &str) -> Option<&Assigned> {
        self.assignments.get(region)
    }

    /// Applies `change`, or refuses it by name and leaves the document as it was.
    pub fn apply(&mut self, change: &Change) -> Result<()> {
        match change {
            Change::Start(m) => {
                if !valid_id(&m.id) || m.revision.trim().is_empty() {
                    return Err(format!(
                        "{:?} is no material id: lower-case letters, digits and dashes, with a \
                         revision",
                        m.id
                    ));
                }
                if self.materials.contains_key(&m.id) {
                    return Err(format!("the project already has a material {}", m.id));
                }
                if m.properties.is_empty() {
                    return Err(format!(
                        "{} has no property yet: add one with its unit, valid range and \
                         uncertainty",
                        m.identity()
                    ));
                }
                for (name, p) in &m.properties {
                    p.validate()?;
                    check_source(name, &p.source)?;
                    if p.revision != m.revision {
                        return Err(format!(
                            "{name} was accepted for revision {}, not {}",
                            p.revision, m.revision
                        ));
                    }
                }
                self.materials.insert(m.id.clone(), vec![m.clone()]);
            }
            Change::Assign { region, assigned } => {
                if !valid_region(region) {
                    return Err(format!(
                        "{region:?} is no region from 04: a region is a part, \
                         mechanical/<part>.json"
                    ));
                }
                if self.revision(assigned).is_none() {
                    return Err(format!(
                        "the project holds no material revision {}",
                        assigned.identity()
                    ));
                }
                if self.assignments.get(region) == Some(assigned) {
                    return Err(format!("{region} already has {}", assigned.identity()));
                }
                self.assignments.insert(region.clone(), assigned.clone());
            }
            Change::Unassign { region } => {
                if self.assignments.remove(region).is_none() {
                    return Err(format!("{region} has no material to remove"));
                }
            }
        }
        Ok(())
    }
}

/// A property a builder enters: refused unless its unit, valid temperature range, uncertainty and
/// evidence are all there.
pub fn entered(
    name: &str,
    value: f64,
    unit: &str,
    uncertainty: Option<f64>,
    valid_k: (f64, f64),
    source: Source,
    revision: &str,
) -> Result<Property> {
    let p = Property {
        name: name.trim().to_owned(),
        unit: unit.trim().to_owned(),
        value,
        uncertainty,
        valid_k,
        source,
        revision: revision.trim().to_owned(),
    };
    p.validate()?;
    check_source(&p.name, &p.source)?;
    Ok(p)
}

/// One property of a substitute against the assigned revision, at the operating point.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub name: String,
    pub old: Option<Answer>,
    pub new: Answer,
}

/// What replacing a region's material does to the selected part.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub region: String,
    pub old: Option<Assigned>,
    pub new: Assigned,
    pub at_k: f64,
    /// The part's volume, m³.
    pub volume_m3: f64,
    /// The mass, kg, with its uncertainty from the density's, or why there is none.
    pub old_mass: Option<std::result::Result<(f64, f64), String>>,
    pub new_mass: std::result::Result<(f64, f64), String>,
    /// Every property either revision states, old and new.
    pub properties: Vec<Compared>,
}

/// The mass of `volume_m3` of `m` at `at_k`, kg, with its uncertainty, or why there is none.
pub fn mass(
    m: &MaterialRevision,
    volume_m3: f64,
    at_k: f64,
) -> std::result::Result<(f64, f64), String> {
    if !(volume_m3.is_finite() && volume_m3 > 0.) {
        return Err("the part has no measured volume".to_owned());
    }
    match query(m, "density", None, at_k) {
        Answer::Unavailable { reason, .. } => Err(format!("no density: {reason}")),
        Answer::Value {
            value,
            unit,
            uncertainty,
        } => {
            let (factor, si) = to_si(1., &unit)?;
            if si != "kg/m3" {
                return Err(format!("the density is in {unit}, not a mass per volume"));
            }
            let kg_m3 = value * factor;
            let u = uncertainty.unwrap_or(0.) * factor;
            Ok((kg_m3 * volume_m3, u * volume_m3))
        }
    }
}

/// What assigning `new` to `region` does, against the revision it has now (`old`), for a part of
/// `volume_m3` at `at_k`.
pub fn effect(
    library: &Library,
    region: &str,
    new: &Assigned,
    volume_m3: f64,
    at_k: f64,
) -> Result<Effect> {
    let substitute = library
        .revision(new)
        .ok_or_else(|| format!("the project holds no material revision {}", new.identity()))?;
    let old = library.assigned(region).cloned();
    let current = old.as_ref().and_then(|a| library.revision(a));
    let names: BTreeSet<&String> = substitute
        .properties
        .keys()
        .chain(current.iter().flat_map(|m| m.properties.keys()))
        .collect();
    let properties = names
        .into_iter()
        .map(|name| Compared {
            name: name.clone(),
            old: current.map(|m| query(m, name, None, at_k)),
            new: query(substitute, name, None, at_k),
        })
        .collect();
    Ok(Effect {
        region: region.to_owned(),
        old,
        new: new.clone(),
        at_k,
        volume_m3,
        old_mass: current.map(|m| mass(m, volume_m3, at_k)),
        new_mass: mass(substitute, volume_m3, at_k),
        properties,
    })
}

/// A number as a status line shows it, to six significant figures.
fn short(v: f64) -> String {
    if v == 0. || !v.is_finite() {
        return format!("{}", if v == 0. { 0. } else { v });
    }
    let digits = 5 - v.abs().log10().floor() as i32;
    let scale = 10f64.powi(digits);
    format!("{}", (v * scale).round() / scale)
}

fn answer_text(a: &Answer) -> String {
    match a {
        Answer::Value {
            value,
            unit,
            uncertainty,
        } => match uncertainty {
            Some(u) => format!("{} ± {} {unit}", short(*value), short(*u)),
            None => format!("{} {unit}", short(*value)),
        },
        Answer::Unavailable { reason, .. } => format!("unavailable ({reason})"),
    }
}

fn mass_text(m: &std::result::Result<(f64, f64), String>) -> String {
    match m {
        Ok((kg, u)) => format!("{} ± {} g", short(kg * 1e3), short(u * 1e3)),
        Err(why) => format!("unavailable ({why})"),
    }
}

impl Effect {
    /// The effect as a builder reads it.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!(
            "{}: {} → {} at {} K",
            self.region,
            self.old
                .as_ref()
                .map_or("no material".to_owned(), Assigned::identity),
            self.new.identity(),
            short(self.at_k)
        )];
        parts.push(format!(
            "mass {} → {} for {} mm³",
            self.old_mass
                .as_ref()
                .map_or("none".to_owned(), mass_text),
            mass_text(&self.new_mass),
            short(self.volume_m3 * 1e9)
        ));
        for c in &self.properties {
            parts.push(format!(
                "{} {} → {}",
                c.name,
                c.old.as_ref().map_or("none".to_owned(), answer_text),
                answer_text(&c.new)
            ));
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steel() -> MaterialRevision {
        let mut m = MaterialRevision::new("steel", "1").expect("an id");
        m.accept(
            entered(
                "density",
                7850.,
                "kg/m3",
                Some(20.),
                (200., 400.),
                Source::Supplier {
                    reference: "datasheet S235 2024".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m.accept(
            entered(
                "thermal_conductivity",
                50.,
                "W/(m K)",
                Some(2.),
                (250., 350.),
                Source::Supplier {
                    reference: "datasheet S235 2024".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m
    }

    /// The coupon of 06: 10.00 g over 100 × 20 × 2 mm is 2,500 kg/m³.
    fn coupon_material() -> MaterialRevision {
        let mut m = MaterialRevision::new("coupon-polymer", "1").expect("an id");
        m.accept(
            entered(
                "density",
                2.5,
                "g/cm3",
                Some(0.02),
                (283.15, 303.15),
                Source::Measured {
                    coupon: "evidence/coupon-c1.csv".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m
    }

    #[test]
    fn a_value_needs_its_unit_range_uncertainty_and_evidence() {
        let supplier = || Source::Supplier {
            reference: "datasheet".into(),
        };
        let no_unit = entered("density", 1., " ", Some(1.), (200., 300.), supplier(), "1");
        assert!(no_unit.expect_err("no unit").contains("no unit"));
        let no_range = entered("density", 1., "kg/m3", Some(1.), (300., 200.), supplier(), "1");
        assert!(no_range.expect_err("no range").contains("valid temperature range"));
        let no_u = entered("density", 1., "kg/m3", None, (200., 300.), supplier(), "1");
        assert!(no_u.expect_err("no uncertainty").contains("uncertainty"));
        let no_evidence = entered(
            "density",
            1.,
            "kg/m3",
            Some(1.),
            (200., 300.),
            Source::Specimen { run: "".into() },
            "1",
        );
        assert!(no_evidence.expect_err("no evidence").contains("evidence"));
    }

    #[test]
    fn a_revision_is_assigned_to_a_part_and_a_substitute_shows_its_effect() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        library.apply(&Change::Start(coupon_material())).expect("started");
        let plate = "mechanical/plate.json";
        let steel_1 = Assigned::parse("steel@1").expect("an identity");
        library
            .apply(&Change::Assign {
                region: plate.into(),
                assigned: steel_1.clone(),
            })
            .expect("assigned");
        assert_eq!(library.assigned(plate), Some(&steel_1));

        // The 04 plate: (80 × 40 − 25π) × 8 mm³.
        let volume_m3 = (3200. - 25. * std::f64::consts::PI) * 8. * 1e-9;
        let substitute = Assigned::parse("coupon-polymer@1").expect("an identity");
        let e = effect(&library, plate, &substitute, volume_m3, 293.15).expect("an effect");
        // By hand: 24,971.6815 mm³ × 7,850 kg/m³ = 196.0277 g ± 0.4994 g; × 2,500 = 62.4292 g
        // ± 0.4994 g (0.02 g/cm³ is 20 kg/m³).
        let (old_kg, old_u) = e.old_mass.clone().expect("a mass").expect("a density");
        let (new_kg, new_u) = e.new_mass.clone().expect("a density");
        assert!((old_kg * 1e3 - 196.027700).abs() < 1e-3, "{old_kg}");
        assert!((new_kg * 1e3 - 62.429204).abs() < 1e-3, "{new_kg}");
        assert!((old_u * 1e3 - 0.499434).abs() < 1e-3, "{old_u}");
        assert!((new_u * 1e3 - 0.499434).abs() < 1e-3, "{new_u}");
        // The substitute states no conductivity: it is named, not zero.
        let k = e
            .properties
            .iter()
            .find(|c| c.name == "thermal_conductivity")
            .expect("compared");
        assert_eq!(k.old.as_ref().and_then(Answer::value), Some(50.));
        assert!(k.new.reason().is_some_and(|r| r.contains("thermal_conductivity")));
        let text = e.summary();
        assert!(text.starts_with("mechanical/plate.json: steel@1 → coupon-polymer@1 at 293.15 K"));
        assert!(text.contains("mass 196.028 ± 0.499434 g → 62.4292 ± 0.499434 g"), "{text}");

        // Nothing changed until it is accepted: the old assignment is kept.
        assert_eq!(library.assigned(plate), Some(&steel_1));
        library
            .apply(&Change::Assign {
                region: plate.into(),
                assigned: substitute.clone(),
            })
            .expect("accepted");
        assert_eq!(library.assigned(plate), Some(&substitute));
    }

    #[test]
    fn the_document_round_trips_and_refuses_what_it_cannot_hold() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        library
            .apply(&Change::Assign {
                region: "mechanical/plate.json".into(),
                assigned: Assigned::parse("steel@1").expect("an identity"),
            })
            .expect("assigned");
        let bytes = library.write();
        let read = Library::read(&bytes).expect("reads");
        assert_eq!(read, library);
        assert_eq!(read.write(), bytes, "a no-op round trip is byte-identical");
        assert!(
            String::from_utf8(bytes.clone())
                .expect("text")
                .contains("\"schema\": \"ailuros.materials/1\"")
        );

        // An unknown revision, a region that is no part, a material started twice, an empty one.
        let mut refused = library.clone();
        let unknown = refused.apply(&Change::Assign {
            region: "mechanical/plate.json".into(),
            assigned: Assigned::parse("steel@2").expect("an identity"),
        });
        assert!(unknown.expect_err("unknown").contains("steel@2"));
        let not_a_part = refused.apply(&Change::Assign {
            region: "electronics/board.kicad_pcb".into(),
            assigned: Assigned::parse("steel@1").expect("an identity"),
        });
        assert!(not_a_part.expect_err("no part").contains("no region from 04"));
        assert!(refused.apply(&Change::Start(steel())).is_err());
        let empty = MaterialRevision::new("empty", "1").expect("an id");
        assert!(
            refused
                .apply(&Change::Start(empty))
                .expect_err("empty")
                .contains("no property")
        );
        assert_eq!(refused, library, "a refused change leaves the document as it was");

        // A document assigning a revision it does not hold is refused on read.
        let text = String::from_utf8(bytes).expect("text");
        let broken = text.replace("\"revision\": \"1\"\n", "\"revision\": \"9\"\n");
        assert_ne!(broken, text);
        assert!(Library::read(broken.as_bytes()).is_err());
    }
}
