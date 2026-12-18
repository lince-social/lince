//! `bench/power.json`: what a bench's supply and return are traced with (Ailuros 12, **Trace
//! supply and return**).
//!
//! The record states three things the contact table and the layout do not:
//!
//! - **the supply**: the two leads an external supply is connected at, and its open-circuit
//!   voltage ([`Supply`]);
//! - **each contact's resistance**, by the hole it is in, measured or estimated ([`ContactOhms`]);
//! - **each load's demand**: the part, its supply and return pins, the current it draws and the
//!   least rail voltage it accepts ([`Load`]);
//! - **each jumper's and cable's resistance** ([`Conductor`]): a bench jumper by the part its two
//!   contact rows use, or a cable that carries one of the supply's leads;
//! - **routed copper replaced by a measured or extracted value** ([`CopperOhms`]), by the board
//!   and the identity the board stores for the track or via.
//!
//! Every value carries where it came from and its own revision, bumped each time it is changed,
//! so a prediction names the exact values it rests on. Nothing here is inferred: a contact with no
//! stated resistance has none, and a trace through it is refused by name rather than given a
//! default.

use serde::{Deserialize, Serialize};

use lince_ailuros_package::manifest::Role;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// The record's package path.
pub const PATH: &str = "bench/power.json";
/// The schema this build reads and writes.
pub const SCHEMA: &str = "lince.bench-power/1";

/// The most contacts, and the most loads, one record may state.
const MAX_ROWS: usize = 4096;
/// The longest source a value may cite.
const MAX_SOURCE: usize = 200;

/// A terminal as the contact table names it: a part reference and a pin.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub part: String,
    pub pin: String,
}

impl Pin {
    /// Its label, `J1.2`: the form the contact table and the sheet display.
    pub fn label(&self) -> String {
        format!("{}.{}", self.part, self.pin)
    }

    /// The pin a label such as `J1.2` names: the part before the last `.`, the pin after it.
    pub fn parse(label: &str) -> Result<Pin, Error> {
        let label = label.trim();
        match label.rsplit_once('.') {
            Some((part, pin)) if !part.trim().is_empty() && !pin.trim().is_empty() => Ok(Pin {
                part: part.trim().to_owned(),
                pin: pin.trim().to_owned(),
            }),
            _ => Err(Error::Refused(format!(
                "{label:?} is not a terminal: write it as the part and the pin, such as J1.2"
            ))),
        }
    }
}

/// Whether a resistance was measured on the built bench or estimated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stated {
    Measured,
    Estimated,
}

impl Stated {
    /// The estimate kind a path segment carries.
    pub fn estimate(self) -> super::Estimate {
        match self {
            Stated::Measured => super::Estimate::Measured,
            Stated::Estimated => super::Estimate::Estimated,
        }
    }
}

/// The external supply: where its two leads are and its open-circuit voltage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supply {
    /// The lead its positive output is connected at.
    pub plus: Pin,
    /// The lead its return is connected at.
    pub minus: Pin,
    pub volts: f64,
    /// Where the voltage was read: a datasheet, a meter, a setting.
    pub source: String,
    pub revision: u32,
}

/// One contact's resistance, by the hole it is in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactOhms {
    pub hole: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

/// What a conductor is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConductorKind {
    /// A protoboard jumper between two contacts.
    Jumper,
    /// A cable or harness conductor.
    Cable,
}

impl ConductorKind {
    pub fn label(self) -> &'static str {
        match self {
            ConductorKind::Jumper => "jumper",
            ConductorKind::Cable => "cable",
        }
    }
}

/// One jumper's or cable's resistance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conductor {
    /// A jumper's part in the layout, or a cable's own name.
    pub part: String,
    pub kind: ConductorKind,
    /// The supply lead a cable carries to the bench or board; `None` for a jumper between two
    /// contacts, which the layout places.
    #[serde(default)]
    pub lead: Option<Pin>,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

/// One routed copper item's resistance, replacing the estimate its geometry gives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopperOhms {
    /// The board member path.
    pub board: String,
    /// The track's or via's stored identity.
    pub uuid: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: u32,
}

/// One load: a part, the pins its current enters and leaves by, what it draws and the least rail
/// voltage it accepts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub supply: Pin,
    #[serde(rename = "return")]
    pub ret: Pin,
    /// Its constant demand, amperes.
    pub amps: f64,
    /// The least rail voltage it accepts; `None` leaves its margin unknown.
    #[serde(default)]
    pub min_volts: Option<f64>,
    pub source: String,
    pub revision: u32,
}

/// `bench/power.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerRecord {
    pub schema: String,
    #[serde(default)]
    pub supply: Option<Supply>,
    /// In hole order.
    #[serde(default)]
    pub contacts: Vec<ContactOhms>,
    /// In part order.
    #[serde(default)]
    pub loads: Vec<Load>,
    /// In part order.
    #[serde(default)]
    pub conductors: Vec<Conductor>,
    /// In board and identity order.
    #[serde(default)]
    pub copper: Vec<CopperOhms>,
}

impl Default for PowerRecord {
    fn default() -> PowerRecord {
        PowerRecord {
            schema: SCHEMA.to_owned(),
            supply: None,
            contacts: Vec::new(),
            loads: Vec::new(),
            conductors: Vec::new(),
            copper: Vec::new(),
        }
    }
}

fn refuse(why: String) -> Error {
    Error::Refused(format!("{PATH}: {why}"))
}

/// A cited source: some text, on one line, not too long.
fn source_text(source: &str) -> Result<String, Error> {
    let source = source.trim();
    if source.is_empty() {
        return Err(refuse(
            "a value needs its source: the meter, datasheet or estimate it came from".to_owned(),
        ));
    }
    if source.chars().count() > MAX_SOURCE || source.chars().any(char::is_control) {
        return Err(refuse(format!(
            "a source is one line of at most {MAX_SOURCE} characters"
        )));
    }
    Ok(source.to_owned())
}

fn pin_ok(pin: &Pin) -> bool {
    let fine = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
    fine(&pin.part) && fine(&pin.pin)
}

impl PowerRecord {
    /// The record `bytes` hold, or an empty one when the project has none yet.
    pub fn read(bytes: Option<&[u8]>) -> Result<PowerRecord, Error> {
        let Some(bytes) = bytes else {
            return Ok(PowerRecord::default());
        };
        let record: PowerRecord = serde_json::from_slice(bytes)
            .map_err(|e| refuse(format!("does not read: {e}")))?;
        if record.schema != SCHEMA {
            return Err(refuse(format!(
                "declares {:?}; this build reads {SCHEMA}",
                record.schema
            )));
        }
        record.validate()?;
        Ok(record)
    }

    /// The record's bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut out =
            serde_json::to_vec_pretty(self).map_err(|e| refuse(format!("cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Every value is finite and of its sign, every row names what it is about once, and every
    /// value cites a source.
    pub fn validate(&self) -> Result<(), Error> {
        if [self.contacts.len(), self.loads.len(), self.conductors.len(), self.copper.len()]
            .into_iter()
            .any(|n| n > MAX_ROWS)
        {
            return Err(refuse(format!(
                "states more than {MAX_ROWS} contacts or loads"
            )));
        }
        if let Some(s) = &self.supply {
            if !(s.volts.is_finite() && s.volts > 0.0) {
                return Err(refuse(format!("a supply of {} V is no supply", s.volts)));
            }
            if !pin_ok(&s.plus) || !pin_ok(&s.minus) || s.plus == s.minus {
                return Err(refuse(
                    "the supply's two leads are two different terminals".to_owned(),
                ));
            }
            source_text(&s.source)?;
        }
        let mut holes = std::collections::BTreeSet::new();
        for c in &self.contacts {
            if c.hole.trim().is_empty() || !holes.insert(c.hole.as_str()) {
                return Err(refuse(format!(
                    "contact {:?} is stated twice or names no hole",
                    c.hole
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "contact {}: {} Ω is not a contact resistance",
                    c.hole, c.ohms
                )));
            }
            source_text(&c.source)?;
        }
        let mut parts = std::collections::BTreeSet::new();
        for l in &self.loads {
            if !pin_ok(&l.supply) || !pin_ok(&l.ret) {
                return Err(refuse(format!(
                    "load {}: its supply and return are two terminals",
                    l.supply.label()
                )));
            }
            // A load is named by the part its current enters; it may leave by another part's
            // pin, as a divider's current leaves by its lower resistor.
            if l.supply == l.ret || !parts.insert(l.supply.part.as_str()) {
                return Err(refuse(format!(
                    "load {} is stated twice, or enters and leaves by one pin",
                    l.supply.part
                )));
            }
            if !(l.amps.is_finite() && l.amps >= 0.0) {
                return Err(refuse(format!(
                    "load {}: {} A is not a demand",
                    l.supply.part, l.amps
                )));
            }
            if l.min_volts.is_some_and(|v| !(v.is_finite() && v > 0.0)) {
                return Err(refuse(format!(
                    "load {}: its least rail voltage is not a voltage",
                    l.supply.part
                )));
            }
            source_text(&l.source)?;
        }
        let mut names = std::collections::BTreeSet::new();
        for c in &self.conductors {
            let name = c.part.trim();
            if name.is_empty() || name.chars().any(char::is_control) || !names.insert(name) {
                return Err(refuse(format!(
                    "conductor {:?} is stated twice or has no name",
                    c.part
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "{} {name}: {} Ω is not a conductor's resistance",
                    c.kind.label(),
                    c.ohms
                )));
            }
            match (c.kind, &c.lead) {
                (ConductorKind::Jumper, Some(_)) => {
                    return Err(refuse(format!(
                        "jumper {name} joins two contacts the layout places; only a cable \
                         carries a supply lead"
                    )));
                }
                (_, Some(lead)) if !pin_ok(lead) => {
                    return Err(refuse(format!("cable {name}: its lead is no terminal")));
                }
                _ => (),
            }
            source_text(&c.source)?;
        }
        let mut items = std::collections::BTreeSet::new();
        for c in &self.copper {
            let fine = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
            if !fine(&c.board) || !fine(&c.uuid) || !items.insert((&c.board, &c.uuid)) {
                return Err(refuse(format!(
                    "copper {} in {} is stated twice or not named",
                    c.uuid, c.board
                )));
            }
            if !(c.ohms.is_finite() && c.ohms > 0.0) {
                return Err(refuse(format!(
                    "copper {}: {} Ω is not a resistance",
                    c.uuid, c.ohms
                )));
            }
            source_text(&c.source)?;
        }
        Ok(())
    }

    /// The resistance stated for the jumper or cable `part`.
    pub fn conductor(&self, part: &str) -> Option<&Conductor> {
        self.conductors.iter().find(|c| c.part == part)
    }

    /// The cables carrying `lead`, in name order.
    pub fn cables_of(&self, lead: &Pin) -> Vec<&Conductor> {
        self.conductors
            .iter()
            .filter(|c| c.lead.as_ref() == Some(lead))
            .collect()
    }

    /// The resistance stated for the copper item `uuid` of `board`.
    pub fn copper_of(&self, board: &str, uuid: &str) -> Option<&CopperOhms> {
        self.copper
            .iter()
            .find(|c| c.board == board && c.uuid == uuid)
    }

    /// States the resistance of the jumper or cable `part`, a new revision of it. Answers the
    /// resistance it replaces.
    pub fn set_conductor(
        &mut self,
        part: &str,
        kind: ConductorKind,
        lead: Option<Pin>,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let part = part.trim();
        let before = self.conductor(part).map(|c| (c.ohms, c.revision));
        let row = Conductor {
            part: part.to_owned(),
            kind,
            lead,
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.conductors.retain(|c| c.part != part);
        next.conductors.push(row);
        next.conductors.sort_by(|a, b| a.part.cmp(&b.part));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    /// States the resistance of the routed copper item `uuid` of `board`, replacing the estimate
    /// its geometry gives. Answers the stated resistance it replaces.
    pub fn set_copper(
        &mut self,
        board: &str,
        uuid: &str,
        ohms: f64,
        stated: (Stated, &str),
    ) -> Result<Option<f64>, Error> {
        let before = self.copper_of(board, uuid).map(|c| (c.ohms, c.revision));
        let row = CopperOhms {
            board: board.to_owned(),
            uuid: uuid.trim().to_owned(),
            ohms,
            basis: stated.0,
            source: source_text(stated.1)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.copper.retain(|c| !(c.board == board && c.uuid == row.uuid));
        next.copper.push(row);
        next.copper
            .sort_by(|a, b| (&a.board, &a.uuid).cmp(&(&b.board, &b.uuid)));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    /// The resistance stated for the contact in `hole`.
    pub fn contact(&self, hole: &str) -> Option<&ContactOhms> {
        self.contacts.iter().find(|c| c.hole == hole)
    }

    /// The load stated for `part`.
    pub fn load_of(&self, part: &str) -> Option<&Load> {
        self.loads.iter().find(|l| l.supply.part == part)
    }

    /// States the supply, a new revision of it.
    pub fn set_supply(
        &mut self,
        plus: Pin,
        minus: Pin,
        volts: f64,
        source: &str,
    ) -> Result<&Supply, Error> {
        let revision = self.supply.as_ref().map_or(1, |s| s.revision.saturating_add(1));
        let mut next = self.clone();
        next.supply = Some(Supply {
            plus,
            minus,
            volts,
            source: source_text(source)?,
            revision,
        });
        next.validate()?;
        *self = next;
        self.supply
            .as_ref()
            .ok_or_else(|| refuse("the supply was not kept".to_owned()))
    }

    /// States the resistance of the contact in `hole`, a new revision of it. Answers the
    /// resistance it replaces.
    pub fn set_contact(
        &mut self,
        hole: &str,
        ohms: f64,
        basis: Stated,
        source: &str,
    ) -> Result<Option<f64>, Error> {
        let hole = hole.trim();
        let before = self.contact(hole).map(|c| (c.ohms, c.revision));
        let row = ContactOhms {
            hole: hole.to_owned(),
            ohms,
            basis,
            source: source_text(source)?,
            revision: before.map_or(1, |(_, r)| r.saturating_add(1)),
        };
        let mut next = self.clone();
        next.contacts.retain(|c| c.hole != hole);
        next.contacts.push(row);
        next.contacts.sort_by(|a, b| a.hole.cmp(&b.hole));
        next.validate()?;
        *self = next;
        Ok(before.map(|(ohms, _)| ohms))
    }

    /// States `supply.part`'s demand, a new revision of it.
    pub fn declare_load(
        &mut self,
        supply: Pin,
        ret: Pin,
        amps: f64,
        min_volts: Option<f64>,
        source: &str,
    ) -> Result<&Load, Error> {
        let part = supply.part.clone();
        let revision = self.load_of(&part).map_or(1, |l| l.revision.saturating_add(1));
        let mut next = self.clone();
        next.loads.retain(|l| l.supply.part != part);
        next.loads.push(Load {
            supply,
            ret,
            amps,
            min_volts,
            source: source_text(source)?,
            revision,
        });
        next.loads.sort_by(|a, b| a.supply.part.cmp(&b.supply.part));
        next.validate()?;
        *self = next;
        self.load_of(&part)
            .ok_or_else(|| refuse(format!("load {part} was not kept")))
    }
}

/// The family `bench/power.json` belongs to, written whole through `Edit::Source`.
pub static BENCH_POWER: Family = Family {
    id: "bench-power",
    directory: "bench/",
    extensions: &["power.json"],
    role: Role::Source,
    operations: &[
        "read",
        "set-supply",
        "set-contact-resistance",
        "declare-load",
        "set-conductor-resistance",
        "replace-copper-estimate",
    ],
};

/// The source handler of [`BENCH_POWER`].
pub struct BenchPower;

impl SourceHandler for BenchPower {
    fn family(&self) -> &'static Family {
        &BENCH_POWER
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        PowerRecord::read(Some(bytes)).map(|_| ())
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
                reason: "the bench power record resolves itself".to_owned(),
            });
        }
        PowerRecord::read(Some(bytes))?;
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match PowerRecord::read(Some(bytes)) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}
