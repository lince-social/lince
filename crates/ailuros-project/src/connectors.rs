//! Connectors of an occurrence and replacement trials against them (02): `assembly/connectors.json`
//! as `ailuros.connectors/1`.
//!
//! **A connector belongs to a design.** It is defined at a selected occurrence and stored against
//! that occurrence's design revision, so every placement of the design carries it: two identical
//! drive pods have the same plug. It holds its mating frame, its numbered contacts with their
//! roles, and each contact's limits, every limit with its unit and its evidence (the source that
//! states it and that source's revision). The four are edited together, as one guarded edit.
//!
//! **A mating belongs to a placement.** Which host connector an occurrence's connector is plugged
//! into is a fact of this configuration ([`Mating`]), not of the design.
//!
//! **A trial fits nothing.** [`trial`] compares a candidate design's connector against the host
//! connector the replaced occurrence is mated to, and answers every condition met, violated or
//! still unverified, each naming both endpoints: the host's contact and the candidate's. An
//! absent rating is unverified, never a zero. A [`Proposal`] keeps a trial in the project without
//! fitting it: no placement, unit or mating changes.
//!
//! **A controller is told apart by its contacts.** An occurrence whose design has a programmable
//! contact ([`Role::Gpio`]) is a controller ([`is_controller`]); one with only fixed signals,
//! supplies and terminals is not.
//!
//! | Member | Contents |
//! | --- | --- |
//! | `connectors` | `{ design, name, gender, keyed, frame: { origin: [3 metres], turn: [3 degrees] }, contacts }` |
//! | `contacts[]` | `{ number, port, role, limits: [{ quantity, value, unit, evidence: { source, revision } }] }` |
//! | `matings` | `{ occurrence, connector, host, host_connector }`: placement slots and connector names |
//! | `proposals` | `{ replaces, candidate, candidate_design, conditions }`: a kept trial |
//!
//! Every decimal is exact text; every id is the scene's `8-4-4-4-12` form. Unknown members are
//! refused, and a file of a newer schema stays read-only, kept as it arrived.

use std::cmp::Ordering;
use std::fmt;

use lince_scene::doc::behavior::compare;
use lince_scene::doc::{Decimal, Document};
use lince_scene::ids::{RevisionId, SlotId};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Error;
use crate::scene::parse_decimal;

/// The schema every connectors file declares.
pub const SCHEMA: &str = "ailuros.connectors/1";
/// Where the project keeps its connectors.
pub const PATH: &str = "assembly/connectors.json";
/// The most contacts one connector holds.
pub const MAX_CONTACTS: usize = 256;
/// The most limits one contact states.
pub const MAX_LIMITS: usize = 8;
/// The longest name, port, quantity, unit or source, in bytes.
pub const MAX_TEXT: usize = 128;

/// Which half of a mating pair a connector is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Gender {
    Plug,
    Socket,
}

impl Gender {
    /// Its name, in lower case.
    pub fn word(self) -> &'static str {
        match self {
            Gender::Plug => "plug",
            Gender::Socket => "socket",
        }
    }

    /// `plug` or `socket`.
    pub fn parse(text: &str) -> Option<Gender> {
        match text {
            "plug" => Some(Gender::Plug),
            "socket" => Some(Gender::Socket),
            _ => None,
        }
    }
}

/// What a contact does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// A supply rail: the host offers current on it and the occupant draws it.
    Supply,
    /// The return of the supply.
    Return,
    /// A directed signal into this side.
    SignalIn,
    /// A directed signal out of this side.
    SignalOut,
    /// A physical terminal with no direction of its own.
    Terminal,
    /// A carried stream into this side.
    StreamIn,
    /// A carried stream out of this side.
    StreamOut,
    /// A programmable pin: firmware decides its direction. What makes a controller.
    Gpio,
    /// A shield or chassis contact.
    Shield,
    /// Present and unconnected.
    Unused,
}

impl Role {
    /// Every role, in the order the editor lists them.
    pub const ALL: [Role; 10] = [
        Role::Supply,
        Role::Return,
        Role::SignalIn,
        Role::SignalOut,
        Role::Terminal,
        Role::StreamIn,
        Role::StreamOut,
        Role::Gpio,
        Role::Shield,
        Role::Unused,
    ];

    /// Its name as typed and stored: `signal-out`.
    pub fn word(self) -> &'static str {
        match self {
            Role::Supply => "supply",
            Role::Return => "return",
            Role::SignalIn => "signal-in",
            Role::SignalOut => "signal-out",
            Role::Terminal => "terminal",
            Role::StreamIn => "stream-in",
            Role::StreamOut => "stream-out",
            Role::Gpio => "gpio",
            Role::Shield => "shield",
            Role::Unused => "unused",
        }
    }

    /// The role a word names.
    pub fn parse(text: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.word() == text)
    }

    /// Whether a host contact of this role takes a candidate contact of role `candidate`. A
    /// candidate contact left unused needs nothing; a host contact left unused offers nothing.
    pub fn takes(self, candidate: Role) -> bool {
        use Role::*;
        matches!(
            (self, candidate),
            (_, Unused)
                | (Supply, Supply)
                | (Return, Return)
                | (Terminal, Terminal)
                | (Shield, Shield)
                | (SignalOut, SignalIn)
                | (SignalIn, SignalOut)
                | (StreamOut, StreamIn)
                | (StreamIn, StreamOut)
                | (Gpio, Gpio | SignalIn | SignalOut)
                | (SignalIn | SignalOut, Gpio)
        )
    }
}

/// An exact decimal, stored as its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exact(pub Decimal);

impl Serialize for Exact {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Exact {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Exact, D::Error> {
        let text = String::deserialize(d)?;
        parse_decimal(&text)
            .map(Exact)
            .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not an exact decimal")))
    }
}

/// Scene ids as their `8-4-4-4-12` text.
mod slot_text {
    use lince_scene::ids::SlotId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(slot: &SlotId, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(slot)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SlotId, D::Error> {
        let text = String::deserialize(d)?;
        crate::objects::parse_pid("placement", &text)
            .map(SlotId)
            .map_err(serde::de::Error::custom)
    }
}

/// See [`slot_text`].
mod revision_text {
    use lince_scene::ids::RevisionId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(key: &RevisionId, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(key)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<RevisionId, D::Error> {
        let text = String::deserialize(d)?;
        crate::objects::parse_pid("design", &text)
            .map(RevisionId)
            .map_err(serde::de::Error::custom)
    }
}

/// Who states a limit, and which revision of that source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// "supplier datasheet 7a", "bench measurement 2026-11-04".
    pub source: String,
    /// The revision of that source, from 1.
    pub revision: u32,
}

/// One limit of a contact: a quantity, its exact value and unit, and its evidence.
///
/// On a host contact it is what the host offers (the current a supply can deliver, the level a
/// signal is driven at); on a candidate it is what the candidate needs or tolerates (the current
/// it draws, the highest level it takes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    /// "current", "voltage".
    pub quantity: String,
    pub value: Exact,
    /// "A", "V".
    pub unit: String,
    pub evidence: Evidence,
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {} ({}, revision {})",
            self.quantity, self.value.0, self.unit, self.evidence.source, self.evidence.revision
        )
    }
}

/// One numbered contact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    /// From 1; a connector's contacts are numbered 1 to n.
    pub number: u32,
    /// The stable port name the contact carries: "V5", "GND", "SENSE".
    pub port: String,
    pub role: Role,
    #[serde(default)]
    pub limits: Vec<Limit>,
}

/// The mating frame: where the connector's mating face stands in the occurrence's own frame, as
/// typed. `turn` is turned about x, then y, then z.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// Metres.
    pub origin: [Exact; 3],
    /// Degrees.
    pub turn: [Exact; 3],
}

/// A connector of a design.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    /// The design revision that carries it.
    #[serde(with = "revision_text")]
    pub design: RevisionId,
    /// Its designator on the design: "J1", "P1".
    pub name: String,
    pub gender: Gender,
    /// Whether a key admits it one way round only.
    pub keyed: bool,
    pub frame: Frame,
    /// Numbered 1 to n, in order.
    pub contacts: Vec<Contact>,
}

impl Connector {
    /// Contact `number`, if it has one.
    pub fn contact(&self, number: u32) -> Option<&Contact> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        self.contacts.get(index).filter(|c| c.number == number)
    }

    /// The connector as a builder reads it.
    pub fn describe(&self) -> String {
        let [x, y, z] = self.frame.origin.map(|e| e.0);
        let [a, b, c] = self.frame.turn.map(|e| e.0);
        let contacts: Vec<String> = self
            .contacts
            .iter()
            .map(|contact| {
                let limits: Vec<String> = contact.limits.iter().map(ToString::to_string).collect();
                if limits.is_empty() {
                    format!("{} {} {}", contact.number, contact.port, contact.role.word())
                } else {
                    format!(
                        "{} {} {} [{}]",
                        contact.number,
                        contact.port,
                        contact.role.word(),
                        limits.join(", ")
                    )
                }
            })
            .collect();
        format!(
            "{} {}{} · frame at ({x}, {y}, {z}) m turned ({a}, {b}, {c})° · {}",
            self.name,
            self.gender.word(),
            if self.keyed { " keyed" } else { "" },
            contacts.join("; ")
        )
    }
}

/// Which host connector an occurrence's connector is plugged into, in this configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mating {
    #[serde(with = "slot_text")]
    pub occurrence: SlotId,
    pub connector: String,
    #[serde(with = "slot_text")]
    pub host: SlotId,
    pub host_connector: String,
}

/// Whether a condition holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Met,
    Violated,
    /// What would decide it is not stated: unknown, never assumed.
    Unverified,
}

impl Verdict {
    /// Its name, in lower case.
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Met => "met",
            Verdict::Violated => "violated",
            Verdict::Unverified => "unverified",
        }
    }
}

/// One endpoint of a condition: a connector of an occurrence and, when the condition is about
/// one, the contact, with the port and role it had when the trial ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    #[serde(with = "slot_text")]
    pub occurrence: SlotId,
    pub connector: String,
    #[serde(default)]
    pub contact: Option<u32>,
    #[serde(default)]
    pub port: Option<String>,
    #[serde(default)]
    pub role: Option<Role>,
}

impl End {
    fn at(occurrence: SlotId, connector: &Connector, number: Option<u32>) -> End {
        let contact = number.and_then(|n| connector.contact(n));
        End {
            occurrence,
            connector: connector.name.clone(),
            contact: number,
            port: contact.map(|c| c.port.clone()),
            role: contact.map(|c| c.role),
        }
    }

    /// The endpoint in words, naming its occurrence with `name`.
    pub fn describe(&self, name: &dyn Fn(SlotId) -> String) -> String {
        let mut out = format!("{} {}", name(self.occurrence), self.connector);
        if let Some(number) = self.contact {
            out.push_str(&format!(" contact {number}"));
            if let (Some(port), Some(role)) = (&self.port, self.role) {
                out.push_str(&format!(" ({port}, {})", role.word()));
            }
        }
        out
    }
}

/// One condition of a trial, with both of its endpoints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    /// What is compared: "gender", "contact 2", "missing return", "current on contact 1".
    pub what: String,
    pub verdict: Verdict,
    pub host: End,
    pub candidate: End,
    /// Why, in a builder's words, with every number and its evidence.
    pub detail: String,
}

impl Condition {
    /// The condition in words, naming occurrences with `name`.
    pub fn describe(&self, name: &dyn Fn(SlotId) -> String) -> String {
        format!(
            "{} {}: host {} · candidate {} · {}",
            self.what,
            self.verdict.word(),
            self.host.describe(name),
            self.candidate.describe(name),
            self.detail
        )
    }
}

/// A replacement trial kept in the project without fitting it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    /// The occurrence the candidate would replace.
    #[serde(with = "slot_text")]
    pub replaces: SlotId,
    /// A placement of the candidate design.
    #[serde(with = "slot_text")]
    pub candidate: SlotId,
    #[serde(with = "revision_text")]
    pub candidate_design: RevisionId,
    /// The conditions as the trial answered them.
    pub conditions: Vec<Condition>,
}

/// A replacement trial: what fitting `candidate`'s design in place of `replaces` would meet,
/// violate and leave unverified. Nothing is fitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trial {
    pub replaces: SlotId,
    pub candidate: SlotId,
    pub candidate_design: RevisionId,
    pub conditions: Vec<Condition>,
}

impl Trial {
    /// How many conditions are met, violated and unverified.
    pub fn counts(&self) -> (usize, usize, usize) {
        let count = |v: Verdict| self.conditions.iter().filter(|c| c.verdict == v).count();
        (
            count(Verdict::Met),
            count(Verdict::Violated),
            count(Verdict::Unverified),
        )
    }

    /// The conditions that failed, in the order they were checked.
    pub fn violated(&self) -> impl Iterator<Item = &Condition> {
        self.conditions
            .iter()
            .filter(|c| c.verdict == Verdict::Violated)
    }

    /// The trial as a proposal to keep.
    pub fn proposal(&self) -> Proposal {
        Proposal {
            replaces: self.replaces,
            candidate: self.candidate,
            candidate_design: self.candidate_design,
            conditions: self.conditions.clone(),
        }
    }
}

/// Everything `assembly/connectors.json` holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connectors {
    /// By design, then name.
    pub connectors: Vec<Connector>,
    /// By occurrence, then connector.
    pub matings: Vec<Mating>,
    /// By replaced occurrence, then candidate.
    pub proposals: Vec<Proposal>,
}

/// The file as stored.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    connectors: Vec<Connector>,
    matings: Vec<Mating>,
    proposals: Vec<Proposal>,
}

/// A change to the connectors, published as one guarded edit
/// ([`crate::session::Edit::Connector`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Define or redefine a connector of a design: its frame, contacts, roles, limits and evidence
    /// together.
    Define(Connector),
    /// Remove a design's connector, and every mating that plugs into or from it.
    Remove { design: RevisionId, name: String },
    /// Plug an occurrence's connector into a host connector, replacing what it was plugged into.
    Mate(Mating),
    /// Unplug an occurrence's connector.
    Unmate { occurrence: SlotId, connector: String },
    /// Keep a trial without fitting it, replacing an earlier one for the same pair.
    Propose(Proposal),
}

impl Connectors {
    /// What `bytes` holds; an absent file is an empty set.
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Connectors, Error> {
        match bytes {
            Some(bytes) => Connectors::read(bytes),
            None => Ok(Connectors::default()),
        }
    }

    /// Reads and validates a connectors file.
    pub fn read(bytes: &[u8]) -> Result<Connectors, Error> {
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|why| bad(format!("is not JSON: {why}")))?;
        match value.get("schema").and_then(serde_json::Value::as_str) {
            Some(SCHEMA) => {}
            Some(other) => {
                return Err(bad(format!(
                    "declares {other:?}; this build reads {SCHEMA} only and keeps a newer file \
                     exactly as it arrived"
                )));
            }
            None => return Err(bad("declares no schema".to_owned())),
        }
        let file: File = serde_json::from_value(value).map_err(|why| bad(why.to_string()))?;
        let set = Connectors {
            connectors: file.connectors,
            matings: file.matings,
            proposals: file.proposals,
        };
        set.validate()?;
        Ok(set)
    }

    /// The file's bytes: pretty JSON and a final newline.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let file = File {
            schema: SCHEMA.to_owned(),
            connectors: self.connectors.clone(),
            matings: self.matings.clone(),
            proposals: self.proposals.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&file).map_err(|why| bad(why.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// The connectors of design `design`, by name.
    pub fn of(&self, design: RevisionId) -> Vec<&Connector> {
        self.connectors
            .iter()
            .filter(|c| c.design == design)
            .collect()
    }

    /// Design `design`'s connector `name`.
    pub fn connector(&self, design: RevisionId, name: &str) -> Option<&Connector> {
        self.connectors
            .iter()
            .find(|c| c.design == design && c.name == name)
    }

    /// The matings of `occurrence`'s connectors.
    pub fn matings_of(&self, occurrence: SlotId) -> Vec<&Mating> {
        self.matings
            .iter()
            .filter(|m| m.occurrence == occurrence)
            .collect()
    }

    /// Checks the whole set: well formed, contacts numbered 1 to n, one connector per design and
    /// name, one mating per occurrence connector, one proposal per pair.
    pub fn validate(&self) -> Result<(), Error> {
        for (i, connector) in self.connectors.iter().enumerate() {
            check_connector(connector)?;
            if self.connectors[..i]
                .iter()
                .any(|c| c.design == connector.design && c.name == connector.name)
            {
                return Err(bad(format!(
                    "defines connector {} of design {} twice",
                    connector.name, connector.design
                )));
            }
        }
        for (i, mating) in self.matings.iter().enumerate() {
            if !valid_text(&mating.connector) || !valid_text(&mating.host_connector) {
                return Err(bad("holds a mating with no connector name".to_owned()));
            }
            if mating.occurrence == mating.host {
                return Err(bad(format!(
                    "mates placement {} with itself",
                    mating.occurrence
                )));
            }
            if self.matings[..i]
                .iter()
                .any(|m| m.occurrence == mating.occurrence && m.connector == mating.connector)
            {
                return Err(bad(format!(
                    "mates connector {} of placement {} twice",
                    mating.connector, mating.occurrence
                )));
            }
        }
        for (i, proposal) in self.proposals.iter().enumerate() {
            if self.proposals[..i]
                .iter()
                .any(|p| p.replaces == proposal.replaces && p.candidate == proposal.candidate)
            {
                return Err(bad(format!(
                    "keeps two proposals for placement {} by {}",
                    proposal.replaces, proposal.candidate
                )));
            }
        }
        Ok(())
    }

    /// Applies `change` against the design `doc`, which must hold every design and placement it
    /// names. The set is unchanged when the change is refused.
    pub fn apply(&mut self, change: &Change, doc: &Document) -> Result<(), Error> {
        let mut next = self.clone();
        match change {
            Change::Define(connector) => {
                if !doc.definitions.contains_key(&connector.design) {
                    return Err(Error::Refused(format!(
                        "design {} is not in the scene, so no connector can be defined on it",
                        connector.design
                    )));
                }
                check_connector(connector).map_err(refusal)?;
                next.connectors
                    .retain(|c| !(c.design == connector.design && c.name == connector.name));
                next.connectors.push(connector.clone());
                // A redefinition that changes the gender leaves no mating of it that no longer
                // mates.
                let of = |slot: SlotId| doc.placements.get(&slot).map(|p| p.definition);
                let mine = |m: &&Mating| {
                    of(m.occurrence) == Some(connector.design) && m.connector == connector.name
                        || of(m.host) == Some(connector.design)
                            && m.host_connector == connector.name
                };
                let stale: Vec<Mating> = next
                    .matings
                    .iter()
                    .filter(mine)
                    .filter(|m| next.mating_problem(m, doc).is_some())
                    .cloned()
                    .collect();
                if let Some(first) = stale.first() {
                    return Err(Error::Refused(format!(
                        "{}: unplug it first",
                        next.mating_problem(first, doc).unwrap_or_default()
                    )));
                }
            }
            Change::Remove { design, name } => {
                if self.connector(*design, name).is_none() {
                    return Err(Error::Refused(format!(
                        "design {design} has no connector {name}"
                    )));
                }
                next.connectors
                    .retain(|c| !(c.design == *design && c.name == *name));
                let of = |slot: SlotId| doc.placements.get(&slot).map(|p| p.definition);
                next.matings.retain(|m| {
                    let plugged = of(m.occurrence) == Some(*design) && m.connector == *name;
                    let hosting = of(m.host) == Some(*design) && m.host_connector == *name;
                    !(plugged || hosting)
                });
            }
            Change::Mate(mating) => {
                if let Some(problem) = self.mating_problem(mating, doc) {
                    return Err(Error::Refused(problem));
                }
                next.matings.retain(|m| {
                    !(m.occurrence == mating.occurrence && m.connector == mating.connector)
                });
                next.matings.push(mating.clone());
            }
            Change::Unmate {
                occurrence,
                connector,
            } => {
                let before = next.matings.len();
                next.matings
                    .retain(|m| !(m.occurrence == *occurrence && m.connector == *connector));
                if next.matings.len() == before {
                    return Err(Error::Refused(format!(
                        "connector {connector} of placement {occurrence} is plugged into nothing"
                    )));
                }
            }
            Change::Propose(proposal) => {
                for slot in [proposal.replaces, proposal.candidate] {
                    if !doc.placements.contains_key(&slot) {
                        return Err(Error::Refused(format!(
                            "placement {slot} is not in the design, so no proposal can name it"
                        )));
                    }
                }
                next.proposals.retain(|p| {
                    !(p.replaces == proposal.replaces && p.candidate == proposal.candidate)
                });
                next.proposals.push(proposal.clone());
            }
        }
        next.connectors
            .sort_by(|a, b| (a.design, &a.name).cmp(&(b.design, &b.name)));
        next.matings
            .sort_by(|a, b| (a.occurrence, &a.connector).cmp(&(b.occurrence, &b.connector)));
        next.proposals
            .sort_by_key(|p| (p.replaces, p.candidate));
        next.validate().map_err(refusal)?;
        *self = next;
        Ok(())
    }

    /// Why `mating` cannot stand in `doc`, if it cannot.
    fn mating_problem(&self, mating: &Mating, doc: &Document) -> Option<String> {
        let design = |slot: SlotId| doc.placements.get(&slot).map(|p| p.definition);
        let Some(own) = design(mating.occurrence) else {
            return Some(format!("placement {} is not in the design", mating.occurrence));
        };
        let Some(host) = design(mating.host) else {
            return Some(format!("placement {} is not in the design", mating.host));
        };
        if mating.occurrence == mating.host {
            return Some("a placement cannot be plugged into itself".to_owned());
        }
        let Some(plug) = self.connector(own, &mating.connector) else {
            return Some(format!(
                "placement {}'s design has no connector {}",
                mating.occurrence, mating.connector
            ));
        };
        let Some(socket) = self.connector(host, &mating.host_connector) else {
            return Some(format!(
                "placement {}'s design has no connector {}",
                mating.host, mating.host_connector
            ));
        };
        if plug.gender == socket.gender {
            return Some(format!(
                "{} and {} are both {}s and cannot be plugged together",
                plug.name,
                socket.name,
                plug.gender.word()
            ));
        }
        None
    }
}

/// Whether placement `slot` is a controller: its design carries a programmable contact.
pub fn is_controller(doc: &Document, set: &Connectors, slot: SlotId) -> bool {
    doc.placements.get(&slot).is_some_and(|placement| {
        set.of(placement.definition)
            .iter()
            .any(|c| c.contacts.iter().any(|contact| contact.role == Role::Gpio))
    })
}

/// Every controller placement of `doc`, by slot.
pub fn controllers(doc: &Document, set: &Connectors) -> Vec<SlotId> {
    doc.placements
        .keys()
        .copied()
        .filter(|slot| is_controller(doc, set, *slot))
        .collect()
}

/// Tries fitting placement `candidate`'s design in place of `replaces`: every host connector
/// `replaces` is plugged into is compared with the candidate's connector of the same name (or
/// its only connector). Nothing is fitted and nothing changes.
pub fn trial(
    doc: &Document,
    set: &Connectors,
    replaces: SlotId,
    candidate: SlotId,
) -> Result<Trial, Error> {
    if replaces == candidate {
        return Err(Error::Refused(
            "a placement cannot be tried as its own replacement".to_owned(),
        ));
    }
    let design = |slot: SlotId| {
        doc.placements
            .get(&slot)
            .map(|p| p.definition)
            .ok_or_else(|| Error::Refused(format!("placement {slot} is not in the design")))
    };
    design(replaces)?;
    let candidate_design = design(candidate)?;
    let matings = set.matings_of(replaces);
    if matings.is_empty() {
        return Err(Error::Refused(format!(
            "placement {replaces} is plugged into no host connector, so there is nothing to try a \
             candidate against: define its connector with the host it mates with first"
        )));
    }
    let offered = set.of(candidate_design);
    let mut conditions = Vec::new();
    for mating in matings {
        let host = set
            .connector(design(mating.host)?, &mating.host_connector)
            .ok_or_else(|| {
                Error::Refused(format!(
                    "placement {}'s design no longer has connector {}",
                    mating.host, mating.host_connector
                ))
            })?;
        let chosen = offered
            .iter()
            .find(|c| c.name == mating.connector)
            .or_else(|| offered.first().filter(|_| offered.len() == 1));
        match chosen {
            Some(plug) => conditions.extend(compare_connectors(mating.host, host, candidate, plug)),
            None => conditions.push(Condition {
                what: "connector".to_owned(),
                verdict: Verdict::Unverified,
                host: End::at(mating.host, host, None),
                candidate: End {
                    occurrence: candidate,
                    connector: mating.connector.clone(),
                    contact: None,
                    port: None,
                    role: None,
                },
                detail: if offered.is_empty() {
                    "the candidate's design defines no connector".to_owned()
                } else {
                    format!(
                        "the candidate's design has no connector {} and more than one other",
                        mating.connector
                    )
                },
            }),
        }
    }
    Ok(Trial {
        replaces,
        candidate,
        candidate_design,
        conditions,
    })
}

/// The conditions of plugging `plug` (the candidate's, at `plug_at`) into `host` (at `host_at`).
fn compare_connectors(
    host_at: SlotId,
    host: &Connector,
    plug_at: SlotId,
    plug: &Connector,
) -> Vec<Condition> {
    let mut out = Vec::new();
    let mut push = |what: String, verdict, h: Option<u32>, c: Option<u32>, detail: String| {
        out.push(Condition {
            what,
            verdict,
            host: End::at(host_at, host, h),
            candidate: End::at(plug_at, plug, c),
            detail,
        })
    };
    // The two halves.
    if host.gender == plug.gender {
        push(
            "gender".to_owned(),
            Verdict::Violated,
            None,
            None,
            format!("both are {}s, which cannot mate", host.gender.word()),
        );
    } else {
        push(
            "gender".to_owned(),
            Verdict::Met,
            None,
            None,
            format!("a {} into a {}", plug.gender.word(), host.gender.word()),
        );
    }
    // The key.
    let keyed = |c: &Connector| if c.keyed { "keyed" } else { "not keyed" };
    push(
        "keying".to_owned(),
        if host.keyed == plug.keyed {
            Verdict::Met
        } else {
            Verdict::Violated
        },
        None,
        None,
        format!("the host is {} and the candidate {}", keyed(host), keyed(plug)),
    );
    // The return, judged apart from the contact order.
    if let Some(supply) = plug.contacts.iter().find(|c| c.role == Role::Supply) {
        let host_return = host.contacts.iter().find(|c| c.role == Role::Return);
        let plug_return = plug.contacts.iter().find(|c| c.role == Role::Return);
        match (host_return, plug_return) {
            (Some(h), Some(c)) => push(
                "return".to_owned(),
                Verdict::Met,
                Some(h.number),
                Some(c.number),
                format!(
                    "the supply returns through host contact {} and candidate contact {}",
                    h.number, c.number
                ),
            ),
            (None, _) => push(
                "missing return".to_owned(),
                Verdict::Violated,
                None,
                Some(supply.number),
                format!(
                    "the candidate draws supply on contact {} and the host connector carries no \
                     return",
                    supply.number
                ),
            ),
            (Some(h), None) => push(
                "missing return".to_owned(),
                Verdict::Violated,
                Some(h.number),
                Some(supply.number),
                format!(
                    "the candidate draws supply on contact {} and returns it on no contact",
                    supply.number
                ),
            ),
        }
    }
    // The contacts, one by one.
    let n = host.contacts.len();
    if n != plug.contacts.len() {
        push(
            "contact count".to_owned(),
            Verdict::Violated,
            None,
            None,
            format!(
                "the host has {n} contact(s) and the candidate {}",
                plug.contacts.len()
            ),
        );
        return out;
    }
    let pairs: Vec<(&Contact, &Contact)> = host.contacts.iter().zip(&plug.contacts).collect();
    let direct: Vec<u32> = pairs
        .iter()
        .filter(|(h, c)| !h.role.takes(c.role))
        .map(|(h, _)| h.number)
        .collect();
    let mirrored = n > 1
        && host
            .contacts
            .iter()
            .zip(plug.contacts.iter().rev())
            .all(|(h, c)| h.role.takes(c.role));
    if !direct.is_empty() && mirrored {
        let first = direct[0];
        let opposite = u32::try_from(n).unwrap_or(u32::MAX) + 1 - first;
        push(
            "mirrored connector".to_owned(),
            Verdict::Violated,
            Some(first),
            Some(first),
            format!(
                "the candidate's contacts mate only in reverse order: host contact {first} takes \
                 candidate contact {opposite}"
            ),
        );
        return out;
    }
    for (h, c) in &pairs {
        let verdict = if h.role.takes(c.role) {
            Verdict::Met
        } else {
            Verdict::Violated
        };
        push(
            format!("contact {}", h.number),
            verdict,
            Some(h.number),
            Some(c.number),
            format!(
                "host {} {} {} candidate {} {}",
                h.port,
                h.role.word(),
                if verdict == Verdict::Met {
                    "takes"
                } else {
                    "does not take"
                },
                c.port,
                c.role.word()
            ),
        );
    }
    // The limits of every contact pair that mates.
    for (h, c) in pairs.iter().filter(|(h, c)| h.role.takes(c.role)) {
        let at = (Some(h.number), Some(c.number));
        if c.role == Role::Supply && !c.limits.iter().any(|l| l.quantity == "current") {
            push(
                format!("current on contact {}", h.number),
                Verdict::Unverified,
                at.0,
                at.1,
                format!(
                    "the candidate's draw on contact {} is not rated: the total is unknown, not \
                     zero",
                    c.number
                ),
            );
        }
        for need in &c.limits {
            let what = format!("{} on contact {}", need.quantity, h.number);
            let Some(offer) = h.limits.iter().find(|l| l.quantity == need.quantity) else {
                push(
                    what,
                    Verdict::Unverified,
                    at.0,
                    at.1,
                    format!(
                        "the candidate states {need}; the host states no {} there",
                        need.quantity
                    ),
                );
                continue;
            };
            if offer.unit != need.unit {
                push(
                    what,
                    Verdict::Unverified,
                    at.0,
                    at.1,
                    format!(
                        "the host states {offer} and the candidate {need}; their units are not \
                         compared"
                    ),
                );
                continue;
            }
            let (verdict, detail) = match need.quantity.as_str() {
                "current" => match compare(need.value.0, offer.value.0) {
                    Ordering::Greater => (
                        Verdict::Violated,
                        format!(
                            "the candidate draws {need}, {} {} more than the host supplies: \
                             {offer}",
                            minus(need.value.0, offer.value.0)
                                .map_or_else(|| "?".to_owned(), |d| d.to_string()),
                            need.unit
                        ),
                    ),
                    _ => (
                        Verdict::Met,
                        format!("the candidate draws {need} of {offer}"),
                    ),
                },
                "voltage" => match compare(offer.value.0, need.value.0) {
                    Ordering::Greater => (
                        Verdict::Violated,
                        format!("the host applies {offer}, above the candidate's {need}"),
                    ),
                    _ => (
                        Verdict::Met,
                        format!("the host applies {offer} within the candidate's {need}"),
                    ),
                },
                other => (
                    Verdict::Unverified,
                    format!("no rule compares {other} yet: host {offer}, candidate {need}"),
                ),
            };
            push(what, verdict, at.0, at.1, detail);
        }
    }
    out
}

/// `a − b`, exactly, when both rescale to one scale.
fn minus(a: Decimal, b: Decimal) -> Option<Decimal> {
    let scale = a.scale.max(b.scale);
    let (a, b) = (a.rescale(scale)?, b.rescale(scale)?);
    Some(Decimal {
        mantissa: a.mantissa.checked_sub(b.mantissa)?,
        scale,
    })
}

/// Reads the contacts a builder types: entries separated by `;`, each
/// `<number> <port> <role> [<quantity>=<value> <unit>]…`, every limit stated by `evidence`.
///
/// `1 V5 supply current=2.00 A; 2 GND return; 3 SENSE signal-out`
pub fn parse_contacts(text: &str, evidence: &Evidence) -> Result<Vec<Contact>, Error> {
    let mut contacts = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let refuse = |why: String| Error::Refused(format!("contact {entry:?}: {why}"));
        let mut tokens = entry.split_whitespace();
        let (Some(number), Some(port), Some(role)) = (tokens.next(), tokens.next(), tokens.next())
        else {
            return Err(refuse("expected a number, a port and a role".to_owned()));
        };
        let number: u32 = number
            .parse()
            .map_err(|_| refuse(format!("{number:?} is not a contact number")))?;
        let role = Role::parse(role).ok_or_else(|| {
            let words: Vec<&str> = Role::ALL.iter().map(|r| r.word()).collect();
            refuse(format!("{role:?} is not a role; one of {}", words.join(", ")))
        })?;
        let mut limits = Vec::new();
        while let Some(stated) = tokens.next() {
            let Some((quantity, value)) = stated.split_once('=') else {
                return Err(refuse(format!(
                    "{stated:?} is not a limit; write quantity=value unit"
                )));
            };
            let value = parse_decimal(value)
                .ok_or_else(|| refuse(format!("{value:?} is not an exact value")))?;
            let unit = tokens
                .next()
                .ok_or_else(|| refuse(format!("{stated} has no unit")))?;
            limits.push(Limit {
                quantity: quantity.to_owned(),
                value: Exact(value),
                unit: unit.to_owned(),
                evidence: evidence.clone(),
            });
        }
        contacts.push(Contact {
            number,
            port: port.to_owned(),
            role,
            limits,
        });
    }
    contacts.sort_by_key(|c| c.number);
    Ok(contacts)
}

fn check_connector(connector: &Connector) -> Result<(), Error> {
    let named = |what: &str| bad(format!("connector {}: {what}", connector.name));
    if !valid_text(&connector.name) {
        return Err(bad(
            "holds a connector whose name is empty, too long or padded".to_owned(),
        ));
    }
    if connector.contacts.is_empty() || connector.contacts.len() > MAX_CONTACTS {
        return Err(named("a connector holds 1 to 256 contacts"));
    }
    for (i, contact) in connector.contacts.iter().enumerate() {
        if usize::try_from(contact.number).ok() != Some(i + 1) {
            return Err(named("its contacts are numbered 1 to n, in order, each once"));
        }
        if !valid_text(&contact.port) {
            return Err(named("every contact names its port"));
        }
        if connector.contacts[..i]
            .iter()
            .any(|c| c.port == contact.port)
        {
            return Err(named(&format!("port {} is on two contacts", contact.port)));
        }
        if contact.limits.len() > MAX_LIMITS {
            return Err(named("a contact states at most eight limits"));
        }
        for (j, limit) in contact.limits.iter().enumerate() {
            if !valid_text(&limit.quantity)
                || !valid_text(&limit.unit)
                || !valid_text(&limit.evidence.source)
                || limit.evidence.revision == 0
            {
                return Err(named(&format!(
                    "contact {}: every limit names its quantity, its unit and its evidence, the \
                     source and its revision from 1",
                    contact.number
                )));
            }
            if contact.limits[..j]
                .iter()
                .any(|l| l.quantity == limit.quantity)
            {
                return Err(named(&format!(
                    "contact {} states {} twice",
                    contact.number, limit.quantity
                )));
            }
        }
    }
    Ok(())
}

fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_TEXT
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

fn bad(why: String) -> Error {
    Error::Unsupported {
        what: PATH.to_owned(),
        reason: why,
    }
}

/// A file-level problem met while applying a change: refused, not unsupported.
fn refusal(error: Error) -> Error {
    match error {
        Error::Unsupported { reason, .. } => Error::Refused(reason),
        other => other,
    }
}
