use std::cmp::Ordering;
use std::fmt;

use lince_scene::doc::behavior::compare;
use lince_scene::doc::{Decimal, Document};
use lince_scene::ids::{RevisionId, SlotId};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Error;
use crate::scene::parse_decimal;

pub mod matching;

pub use matching::{BudgetCheck, Layer, Rule, Share, in_base, rule, shared_budgets};

pub const SCHEMA: &str = "ailuros.connectors/1";
pub const PATH: &str = "assembly/connectors.json";
pub const MAX_CONTACTS: usize = 256;
pub const MAX_LIMITS: usize = 8;
pub const MAX_TEXT: usize = 128;
pub const MAX_MECHANICS: usize = 16;
pub const MAX_CAPABILITIES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Gender {
    Plug,
    Socket,
}

impl Gender {
    pub fn word(self) -> &'static str {
        match self {
            Gender::Plug => "plug",
            Gender::Socket => "socket",
        }
    }

    pub fn parse(text: &str) -> Option<Gender> {
        match text {
            "plug" => Some(Gender::Plug),
            "socket" => Some(Gender::Socket),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Supply,
    Return,
    SignalIn,
    SignalOut,
    Terminal,
    StreamIn,
    StreamOut,
    Gpio,
    Shield,
    Unused,
}

impl Role {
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

    pub fn parse(text: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.word() == text)
    }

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

mod slot_option {
    use lince_scene::ids::SlotId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(slot: &Option<SlotId>, s: S) -> Result<S::Ok, S::Error> {
        match slot {
            Some(slot) => s.collect_str(slot),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SlotId>, D::Error> {
        let text = String::deserialize(d)?;
        crate::objects::parse_pid("placement", &text)
            .map(|pid| Some(SlotId(pid)))
            .map_err(serde::de::Error::custom)
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub source: String,
    pub revision: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub min: Exact,
    pub max: Exact,
}

impl Range {
    pub fn parse(text: &str) -> Option<Range> {
        let (min, max) = text.split_once("..")?;
        Some(Range {
            min: Exact(parse_decimal(min)?),
            max: Exact(parse_decimal(max)?),
        })
    }

    pub fn holds(&self, value: Decimal) -> bool {
        compare(self.min.0, value) != Ordering::Greater
            && compare(value, self.max.0) != Ordering::Greater
    }

    pub fn ordered(&self) -> bool {
        compare(self.min.0, self.max.0) != Ordering::Greater
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub quantity: String,
    pub value: Exact,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
    pub evidence: Evidence,
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.quantity, self.value.0, self.unit)?;
        match &self.range {
            Some(range) => write!(
                f,
                ", range {} to {} {}",
                range.min.0, range.max.0, self.unit
            )?,
            None => write!(f, ", range not stated")?,
        }
        write!(
            f,
            " ({}, revision {})",
            self.evidence.source, self.evidence.revision
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub number: u32,
    pub port: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    #[serde(default)]
    pub limits: Vec<Limit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    pub name: String,
    pub first: u32,
    pub last: u32,
}

impl Protocol {
    pub fn parse(text: &str) -> Option<Protocol> {
        let (name, revisions) = text.rsplit_once('/')?;
        let (first, last) = match revisions.split_once("..") {
            Some((first, last)) => (first.parse().ok()?, last.parse().ok()?),
            None => {
                let only = revisions.parse().ok()?;
                (only, only)
            }
        };
        Some(Protocol {
            name: name.to_owned(),
            first,
            last,
        })
    }

    pub fn describe(&self) -> String {
        if self.first == self.last {
            format!("{} revision {}", self.name, self.first)
        } else {
            format!("{} revisions {} to {}", self.name, self.first, self.last)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<Limit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
}

impl Terms {
    pub fn is_empty(&self) -> bool {
        self.limits.is_empty() && self.offers.is_empty() && self.requires.is_empty()
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.limits.is_empty() {
            let limits: Vec<String> = self.limits.iter().map(ToString::to_string).collect();
            parts.push(format!("conditions: {}", limits.join("; ")));
        }
        if !self.offers.is_empty() {
            parts.push(format!("offers: {}", self.offers.join(", ")));
        }
        if !self.requires.is_empty() {
            parts.push(format!("requires: {}", self.requires.join(", ")));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    #[serde(with = "revision_text")]
    pub design: RevisionId,
    pub port: String,
    pub limit: Limit,
}

impl Budget {
    pub fn describe(&self) -> String {
        format!("shared {} budget on {}: {}", self.limit.quantity, self.port, self.limit)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fastening {
    pub name: String,
    pub at: [Exact; 3],
    pub axis: [Exact; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub min: [Exact; 3],
    pub max: [Exact; 3],
}

impl Block {
    pub fn solid(&self) -> bool {
        (0..3).all(|i| compare(self.min[i].0, self.max[i].0) == Ordering::Less)
    }

    pub fn describe(&self) -> String {
        format!("{} to {} m", point(&self.min), point(&self.max))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub along: [Exact; 3],
    pub limit: Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Freedom {
    Slide,
    Turn,
}

impl Freedom {
    pub fn word(self) -> &'static str {
        match self {
            Freedom::Slide => "slide",
            Freedom::Turn => "turn",
        }
    }

    pub fn parse(text: &str) -> Option<Freedom> {
        match text {
            "slide" => Some(Freedom::Slide),
            "turn" => Some(Freedom::Turn),
            _ => None,
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Freedom::Slide => "m",
            Freedom::Turn => "°",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub freedom: Freedom,
    pub axis: [Exact; 3],
    pub range: Range,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mechanics {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fastenings: Vec<Fastening>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occupied: Vec<Block>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removal: Vec<Block>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<Load>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motion: Vec<Motion>,
}

impl Mechanics {
    pub fn is_empty(&self) -> bool {
        self.fastenings.is_empty()
            && self.occupied.is_empty()
            && self.removal.is_empty()
            && self.loads.is_empty()
            && self.motion.is_empty()
    }

    pub fn describe(&self) -> String {
        let list = |items: Vec<String>| -> String {
            if items.is_empty() {
                "not described".to_owned()
            } else {
                items.join("; ")
            }
        };
        let fastened = self
            .fastenings
            .iter()
            .map(|f| format!("{} at {} m along {}", f.name, point(&f.at), point(&f.axis)))
            .collect();
        let occupied = self.occupied.iter().map(Block::describe).collect();
        let removal = self.removal.iter().map(Block::describe).collect();
        let loads = self
            .loads
            .iter()
            .map(|l| format!("{} along {}", l.limit, point(&l.along)))
            .collect();
        let motion = self
            .motion
            .iter()
            .map(|m| {
                let (way, unit) = match m.freedom {
                    Freedom::Slide => ("along", " m"),
                    Freedom::Turn => ("about", "°"),
                };
                format!(
                    "{} {way} {} from {} to {}{unit}",
                    m.freedom.word(),
                    point(&m.axis),
                    m.range.min.0,
                    m.range.max.0,
                )
            })
            .collect();
        format!(
            "fastening points: {} · occupied volume: {} · removal volume: {} · loads: {} · \
             permitted motion: {}",
            list(fastened),
            list(occupied),
            list(removal),
            list(loads),
            list(motion),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interior {
    Unknown,
    Modelled,
}

impl Interior {
    pub fn word(self) -> &'static str {
        match self {
            Interior::Unknown => "unknown",
            Interior::Modelled => "modelled",
        }
    }

    pub fn parse(text: &str) -> Option<Interior> {
        match text {
            "unknown" => Some(Interior::Unknown),
            "modelled" => Some(Interior::Modelled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    #[serde(with = "revision_text")]
    pub design: RevisionId,
    pub min: [Exact; 3],
    pub max: [Exact; 3],
    pub interior: Interior,
    pub evidence: Evidence,
}

impl Envelope {
    pub fn describe(&self) -> String {
        format!(
            "envelope {} to {} m ({}, revision {}) · interior {}",
            point(&self.min),
            point(&self.max),
            self.evidence.source,
            self.evidence.revision,
            self.interior.word()
        )
    }
}

fn point(v: &[Exact; 3]) -> String {
    format!("({}, {}, {})", v[0].0, v[1].0, v[2].0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub origin: [Exact; 3],
    pub turn: [Exact; 3],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    #[serde(with = "revision_text")]
    pub design: RevisionId,
    pub name: String,
    pub gender: Gender,
    pub keyed: bool,
    pub frame: Frame,
    pub contacts: Vec<Contact>,
    #[serde(default, skip_serializing_if = "Mechanics::is_empty")]
    pub mechanics: Mechanics,
    #[serde(default, skip_serializing_if = "Terms::is_empty")]
    pub terms: Terms,
}

impl Connector {
    pub fn contact(&self, number: u32) -> Option<&Contact> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        self.contacts.get(index).filter(|c| c.number == number)
    }

    pub fn describe(&self) -> String {
        let [x, y, z] = self.frame.origin.map(|e| e.0);
        let [a, b, c] = self.frame.turn.map(|e| e.0);
        let contacts: Vec<String> = self
            .contacts
            .iter()
            .map(|contact| {
                let limits: Vec<String> = contact.limits.iter().map(ToString::to_string).collect();
                let mut order = contact
                    .order
                    .map_or_else(String::new, |order| format!(" order {order}"));
                if let Some(protocol) = &contact.protocol {
                    order.push_str(&format!(" protocol {}", protocol.describe()));
                }
                if limits.is_empty() {
                    format!(
                        "{} {} {}{order}",
                        contact.number,
                        contact.port,
                        contact.role.word()
                    )
                } else {
                    format!(
                        "{} {} {}{order} [{}]",
                        contact.number,
                        contact.port,
                        contact.role.word(),
                        limits.join(", ")
                    )
                }
            })
            .collect();
        let mut out = format!(
            "{} {}{} · frame at ({x}, {y}, {z}) m turned ({a}, {b}, {c})° · {} · {}",
            self.name,
            self.gender.word(),
            if self.keyed { " keyed" } else { "" },
            contacts.join("; "),
            self.mechanics.describe()
        );
        if !self.terms.is_empty() {
            out.push_str(" · ");
            out.push_str(&self.terms.describe());
        }
        out
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Met,
    Violated,
    Unverified,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Met => "met",
            Verdict::Violated => "violated",
            Verdict::Unverified => "unverified",
        }
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub what: String,
    pub verdict: Verdict,
    pub host: End,
    pub candidate: End,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
}

impl Condition {
    pub fn describe(&self, name: &dyn Fn(SlotId) -> String) -> String {
        let layer = self
            .layer
            .map_or_else(String::new, |layer| format!(" [{}]", layer.word()));
        format!(
            "{}{layer} {}: host {} · candidate {} · {}",
            self.what,
            self.verdict.word(),
            self.host.describe(name),
            self.candidate.describe(name),
            self.detail
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    #[serde(with = "slot_text")]
    pub replaces: SlotId,
    #[serde(with = "slot_text")]
    pub candidate: SlotId,
    #[serde(with = "revision_text")]
    pub candidate_design: RevisionId,
    pub conditions: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "slot_option")]
    pub through: Option<SlotId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<Lost>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lost {
    #[serde(with = "slot_text")]
    pub occurrence: SlotId,
    pub connector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    pub verdict: Verdict,
    pub because: Vec<String>,
}

impl Lost {
    pub fn describe(&self, name: &dyn Fn(SlotId) -> String) -> String {
        format!(
            "{} {} {} ({}: {})",
            name(self.occurrence),
            self.connector,
            self.port
                .as_ref()
                .map_or_else(|| "(all of it)".to_owned(), |port| port.clone()),
            if self.verdict == Verdict::Violated {
                "lost"
            } else {
                "not established"
            },
            self.because.join(", ")
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapped {
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    #[serde(with = "slot_text")]
    pub replaced: SlotId,
    #[serde(with = "slot_text")]
    pub candidate: SlotId,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "slot_option")]
    pub through: Option<SlotId>,
    pub previous: Vec<Mating>,
    pub made: Vec<Mating>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mount: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mapping: Vec<Mapped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed: Vec<Mapped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released: Vec<crate::bindings::Binding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trial {
    pub replaces: SlotId,
    pub candidate: SlotId,
    pub candidate_design: RevisionId,
    pub through: Option<SlotId>,
    pub conditions: Vec<Condition>,
    pub lost: Vec<Lost>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    #[serde(with = "revision_text")]
    pub design: RevisionId,
    pub host_side: String,
    pub candidate_side: String,
    pub mass: Limit,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub losses: Vec<Limit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Limit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failure_modes: Vec<String>,
}

pub const ADAPTER_LOSSES: [&str; 3] = ["drop", "current", "power"];

impl Adapter {
    pub fn describe(&self) -> String {
        let losses: Vec<String> = self.losses.iter().map(ToString::to_string).collect();
        format!(
            "adapter {} to {} · {} · losses: {} · delay: {} · failure modes: {}",
            self.host_side,
            self.candidate_side,
            self.mass,
            if losses.is_empty() {
                "none stated".to_owned()
            } else {
                losses.join("; ")
            },
            self.delay
                .as_ref()
                .map_or_else(|| "none stated".to_owned(), ToString::to_string),
            if self.failure_modes.is_empty() {
                "none stated".to_owned()
            } else {
                self.failure_modes.join(", ")
            }
        )
    }

    pub fn loss(&self, quantity: &str) -> Option<&Limit> {
        self.losses.iter().find(|l| l.quantity == quantity)
    }
}

impl Trial {
    pub fn counts(&self) -> (usize, usize, usize) {
        let count = |v: Verdict| self.conditions.iter().filter(|c| c.verdict == v).count();
        (
            count(Verdict::Met),
            count(Verdict::Violated),
            count(Verdict::Unverified),
        )
    }

    pub fn violated(&self) -> impl Iterator<Item = &Condition> {
        self.conditions
            .iter()
            .filter(|c| c.verdict == Verdict::Violated)
    }

    pub fn proposal(&self) -> Proposal {
        Proposal {
            replaces: self.replaces,
            candidate: self.candidate,
            candidate_design: self.candidate_design,
            conditions: self.conditions.clone(),
            through: self.through,
            lost: self.lost.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connectors {
    pub connectors: Vec<Connector>,
    pub matings: Vec<Mating>,
    pub proposals: Vec<Proposal>,
    pub envelopes: Vec<Envelope>,
    pub budgets: Vec<Budget>,
    pub adapters: Vec<Adapter>,
    pub replacements: Vec<Replacement>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    connectors: Vec<Connector>,
    matings: Vec<Mating>,
    proposals: Vec<Proposal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    envelopes: Vec<Envelope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    budgets: Vec<Budget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    adapters: Vec<Adapter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    replacements: Vec<Replacement>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Define(Connector),
    Remove { design: RevisionId, name: String },
    Mate(Mating),
    Unmate { occurrence: SlotId, connector: String },
    Propose(Proposal),
    Envelope(Envelope),
    ClearEnvelope { design: RevisionId },
    Budget(Budget),
    RemoveBudget {
        design: RevisionId,
        port: String,
        quantity: String,
    },
    Adapter(Adapter),
    RemoveAdapter { design: RevisionId },
    Replace(Replacement),
    Restore { replaced: SlotId, candidate: SlotId },
}

impl Connectors {
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Connectors, Error> {
        match bytes {
            Some(bytes) => Connectors::read(bytes),
            None => Ok(Connectors::default()),
        }
    }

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
            envelopes: file.envelopes,
            budgets: file.budgets,
            adapters: file.adapters,
            replacements: file.replacements,
        };
        set.validate()?;
        Ok(set)
    }

    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let file = File {
            schema: SCHEMA.to_owned(),
            connectors: self.connectors.clone(),
            matings: self.matings.clone(),
            proposals: self.proposals.clone(),
            envelopes: self.envelopes.clone(),
            budgets: self.budgets.clone(),
            adapters: self.adapters.clone(),
            replacements: self.replacements.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&file).map_err(|why| bad(why.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn of(&self, design: RevisionId) -> Vec<&Connector> {
        self.connectors
            .iter()
            .filter(|c| c.design == design)
            .collect()
    }

    pub fn connector(&self, design: RevisionId, name: &str) -> Option<&Connector> {
        self.connectors
            .iter()
            .find(|c| c.design == design && c.name == name)
    }

    pub fn budgets_of(&self, design: RevisionId) -> Vec<&Budget> {
        self.budgets.iter().filter(|b| b.design == design).collect()
    }

    pub fn envelope(&self, design: RevisionId) -> Option<&Envelope> {
        self.envelopes.iter().find(|e| e.design == design)
    }

    pub fn adapter_of(&self, design: RevisionId) -> Option<&Adapter> {
        self.adapters.iter().find(|a| a.design == design)
    }

    pub fn replacement_of(&self, candidate: SlotId) -> Option<&Replacement> {
        self.replacements.iter().find(|r| r.candidate == candidate)
    }

    pub fn matings_of(&self, occurrence: SlotId) -> Vec<&Mating> {
        self.matings
            .iter()
            .filter(|m| m.occurrence == occurrence)
            .collect()
    }

    pub fn validate(&self) -> Result<(), Error> {
        for (i, adapter) in self.adapters.iter().enumerate() {
            let of = |why: String| bad(format!("the adapter of design {}: {why}", adapter.design));
            if let Some(why) = adapter_problem(adapter) {
                return Err(of(why));
            }
            if self.adapters[..i].iter().any(|a| a.design == adapter.design) {
                return Err(of("it is stated twice".to_owned()));
            }
            for side in [&adapter.host_side, &adapter.candidate_side] {
                if self.connector(adapter.design, side).is_none() {
                    return Err(of(format!(
                        "its design has no connector {side}; define both of its connectors first"
                    )));
                }
            }
            if self.envelope(adapter.design).is_none() {
                return Err(of(
                    "an adapter is a part with its own space; describe its design's envelope first"
                        .to_owned(),
                ));
            }
        }
        for (i, budget) in self.budgets.iter().enumerate() {
            if let Some(why) = budget_problem(budget) {
                return Err(bad(format!(
                    "the budget on {} of design {}: {why}",
                    budget.port, budget.design
                )));
            }
            if self.budgets[..i].iter().any(|b| {
                b.design == budget.design
                    && b.port == budget.port
                    && b.limit.quantity == budget.limit.quantity
            }) {
                return Err(bad(format!(
                    "shares the {} budget on {} of design {} twice",
                    budget.limit.quantity, budget.port, budget.design
                )));
            }
        }
        for (i, envelope) in self.envelopes.iter().enumerate() {
            if let Some(why) = envelope_problem(envelope) {
                return Err(bad(format!("the envelope of design {}: {why}", envelope.design)));
            }
            if self.envelopes[..i]
                .iter()
                .any(|e| e.design == envelope.design)
            {
                return Err(bad(format!(
                    "describes the envelope of design {} twice",
                    envelope.design
                )));
            }
        }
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
        for (i, r) in self.replacements.iter().enumerate() {
            let of = |why: String| {
                bad(format!(
                    "the replacement of placement {} by {}: {why}",
                    r.replaced, r.candidate
                ))
            };
            if r.replaced == r.candidate {
                return Err(of("a placement does not replace itself".to_owned()));
            }
            if self.replacements[..i]
                .iter()
                .any(|k| k.candidate == r.candidate)
            {
                return Err(of("its candidate keeps a second replacement".to_owned()));
            }
            let matings = r.previous.iter().chain(&r.made);
            if matings.into_iter().any(|m| {
                !valid_text(&m.connector) || !valid_text(&m.host_connector) || m.occurrence == m.host
            }) {
                return Err(of("it keeps a mating that cannot stand".to_owned()));
            }
            let texts = r
                .key
                .iter()
                .chain(r.mapping.iter().chain(&r.renamed).flat_map(|m| {
                    std::iter::once(&m.from).chain(&m.to)
                }));
            if texts.into_iter().any(|text| !valid_text(text)) {
                return Err(of(
                    "a key or a mapped port is not plain text of 1 to 128 bytes".to_owned(),
                ));
            }
            if r.renamed.iter().any(|m| m.to.is_none()) {
                return Err(of("a renamed binding names the port it was renamed to".to_owned()));
            }
            for binding in &r.released {
                binding
                    .validate()
                    .map_err(|e| of(format!("a released binding: {e}")))?;
            }
        }
        Ok(())
    }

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
                if let Some(what) = unranged(connector) {
                    return Err(Error::Refused(format!(
                        "connector {}: {what} states no range; every limit states the range its \
                         source gives it over, as range=min..max after its unit",
                        connector.name
                    )));
                }
                next.connectors
                    .retain(|c| !(c.design == connector.design && c.name == connector.name));
                next.connectors.push(connector.clone());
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
                for slot in [proposal.replaces, proposal.candidate]
                    .into_iter()
                    .chain(proposal.through)
                {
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
            Change::Envelope(envelope) => {
                if !doc.definitions.contains_key(&envelope.design) {
                    return Err(Error::Refused(format!(
                        "design {} is not in the scene, so no envelope can be described on it",
                        envelope.design
                    )));
                }
                if let Some(why) = envelope_problem(envelope) {
                    return Err(Error::Refused(format!("the envelope: {why}")));
                }
                next.envelopes.retain(|e| e.design != envelope.design);
                next.envelopes.push(envelope.clone());
            }
            Change::ClearEnvelope { design } => {
                if self.envelope(*design).is_none() {
                    return Err(Error::Refused(format!(
                        "design {design} has no envelope described"
                    )));
                }
                next.envelopes.retain(|e| e.design != *design);
            }
            Change::Budget(budget) => {
                if !doc.definitions.contains_key(&budget.design) {
                    return Err(Error::Refused(format!(
                        "design {} is not in the scene, so it shares no budget",
                        budget.design
                    )));
                }
                if let Some(why) = budget_problem(budget) {
                    return Err(Error::Refused(format!(
                        "the budget on {}: {why}",
                        budget.port
                    )));
                }
                if budget.limit.range.is_none() {
                    return Err(Error::Refused(format!(
                        "the budget on {} states no range; every limit states the range its \
                         source gives it over, as range=min..max after its unit",
                        budget.port
                    )));
                }
                let carried = self.of(budget.design).iter().any(|connector| {
                    connector.contacts.iter().any(|c| c.port == budget.port)
                });
                if !carried {
                    return Err(Error::Refused(format!(
                        "no contact of the design's connectors carries {}, so no occupant can \
                         draw on a budget there: define the connector first",
                        budget.port
                    )));
                }
                next.budgets.retain(|b| {
                    !(b.design == budget.design
                        && b.port == budget.port
                        && b.limit.quantity == budget.limit.quantity)
                });
                next.budgets.push(budget.clone());
            }
            Change::Adapter(adapter) => {
                if !doc.definitions.contains_key(&adapter.design) {
                    return Err(Error::Refused(format!(
                        "design {} is not in the scene, so it cannot be an adapter",
                        adapter.design
                    )));
                }
                if let Some(why) = adapter_problem(adapter) {
                    return Err(Error::Refused(format!("the adapter: {why}")));
                }
                let limits = std::iter::once(&adapter.mass)
                    .chain(&adapter.losses)
                    .chain(&adapter.delay);
                for limit in limits {
                    if limit.range.is_none() {
                        return Err(Error::Refused(format!(
                            "the adapter's {} states no range; every limit states the range its \
                             source gives it over, as range=min..max after its unit",
                            limit.quantity
                        )));
                    }
                }
                next.adapters.retain(|a| a.design != adapter.design);
                next.adapters.push(adapter.clone());
            }
            Change::RemoveAdapter { design } => {
                if self.adapter_of(*design).is_none() {
                    return Err(Error::Refused(format!("design {design} is not an adapter")));
                }
                next.adapters.retain(|a| a.design != *design);
            }
            Change::RemoveBudget {
                design,
                port,
                quantity,
            } => {
                let before = next.budgets.len();
                next.budgets.retain(|b| {
                    !(b.design == *design && b.port == *port && b.limit.quantity == *quantity)
                });
                if next.budgets.len() == before {
                    return Err(Error::Refused(format!(
                        "design {design} shares no {quantity} budget on {port}"
                    )));
                }
            }
            Change::Replace(replacement) => next.replace(replacement, doc)?,
            Change::Restore {
                replaced,
                candidate,
            } => next.restore(*replaced, *candidate, doc)?,
        }
        next.replacements
            .sort_by_key(|r| (r.replaced, r.candidate));
        next.adapters.sort_by_key(|a| a.design);
        next.budgets.sort_by(|a, b| {
            (a.design, &a.port, &a.limit.quantity).cmp(&(b.design, &b.port, &b.limit.quantity))
        });
        next.envelopes.sort_by_key(|e| e.design);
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

    fn replace(&mut self, r: &Replacement, doc: &Document) -> Result<(), Error> {
        for slot in [r.replaced, r.candidate].into_iter().chain(r.through) {
            if !doc.placements.contains_key(&slot) {
                return Err(Error::Refused(format!(
                    "placement {slot} is not in the design, so no replacement can name it"
                )));
            }
        }
        let adapter_is_one = r.through.is_some_and(|t| t == r.replaced || t == r.candidate);
        if r.replaced == r.candidate || adapter_is_one {
            return Err(Error::Refused(
                "the replaced placement, the candidate and the adapter are three parts".to_owned(),
            ));
        }
        let naming = |m: &Mating| m.occurrence == r.replaced || m.host == r.replaced;
        let mut standing: Vec<&Mating> = self.matings.iter().filter(|m| naming(*m)).collect();
        let mut previous: Vec<&Mating> = r.previous.iter().collect();
        let order = |a: &&Mating, b: &&Mating| {
            (a.occurrence, &a.connector).cmp(&(b.occurrence, &b.connector))
        };
        standing.sort_by(order);
        previous.sort_by(order);
        if standing != previous {
            return Err(Error::Refused(format!(
                "what is plugged into or from placement {} changed since the replacement was \
                 previewed; preview it again",
                r.replaced
            )));
        }
        let fitted = [Some(r.candidate), r.through];
        if let Some(m) = self.matings.iter().find(|m| {
            fitted.contains(&Some(m.occurrence)) || fitted.contains(&Some(m.host))
        }) {
            return Err(Error::Refused(format!(
                "placement {} is plugged into placement {} already; a part is fitted from \
                 unplugged, so unplug it first",
                m.occurrence, m.host
            )));
        }
        if self.replacement_of(r.candidate).is_some() {
            return Err(Error::Refused(format!(
                "placement {} already keeps the configuration it replaced; restore that first",
                r.candidate
            )));
        }
        if let Some(m) = r.made.iter().find(|m| naming(*m)) {
            return Err(Error::Refused(format!(
                "a replacement makes no mating with the placement it replaces, as connector {} \
                 of placement {} would",
                m.connector, m.occurrence
            )));
        }
        self.matings.retain(|m| !naming(m));
        for m in &r.made {
            if let Some(problem) = self.mating_problem(m, doc) {
                return Err(Error::Refused(problem));
            }
            if self
                .matings
                .iter()
                .any(|x| x.occurrence == m.occurrence && x.connector == m.connector)
            {
                return Err(Error::Refused(format!(
                    "connector {} of placement {} would be plugged in twice",
                    m.connector, m.occurrence
                )));
            }
            self.matings.push(m.clone());
        }
        self.replacements.push(r.clone());
        Ok(())
    }

    fn restore(
        &mut self,
        replaced: SlotId,
        candidate: SlotId,
        doc: &Document,
    ) -> Result<(), Error> {
        let Some(r) = self
            .replacement_of(candidate)
            .filter(|r| r.replaced == replaced)
            .cloned()
        else {
            return Err(Error::Refused(format!(
                "placement {candidate} keeps no configuration of placement {replaced} to restore"
            )));
        };
        if let Some(gone) = r.made.iter().find(|m| !self.matings.contains(m)) {
            return Err(Error::Refused(format!(
                "connector {} of placement {} is no longer plugged into placement {} {} as the \
                 replacement left it; plug it back first, so the restore undoes exactly what the \
                 replacement did",
                gone.connector, gone.occurrence, gone.host, gone.host_connector
            )));
        }
        self.matings.retain(|m| !r.made.contains(m));
        for m in &r.previous {
            if let Some(problem) = self.mating_problem(m, doc) {
                return Err(Error::Refused(problem));
            }
            if let Some(now) = self
                .matings
                .iter()
                .find(|x| x.occurrence == m.occurrence && x.connector == m.connector)
            {
                return Err(Error::Refused(format!(
                    "connector {} of placement {} is plugged into placement {} {} now; unplug it \
                     first",
                    m.connector, m.occurrence, now.host, now.host_connector
                )));
            }
            self.matings.push(m.clone());
        }
        self.replacements
            .retain(|k| !(k.replaced == replaced && k.candidate == candidate));
        Ok(())
    }
}

pub fn is_controller(doc: &Document, set: &Connectors, slot: SlotId) -> bool {
    doc.placements.get(&slot).is_some_and(|placement| {
        set.of(placement.definition)
            .iter()
            .any(|c| c.contacts.iter().any(|contact| contact.role == Role::Gpio))
    })
}

pub fn controllers(doc: &Document, set: &Connectors) -> Vec<SlotId> {
    doc.placements
        .keys()
        .copied()
        .filter(|slot| is_controller(doc, set, *slot))
        .collect()
}

pub(crate) fn chosen<'a>(offered: &[&'a Connector], name: &str) -> Option<&'a Connector> {
    offered
        .iter()
        .find(|c| c.name == name)
        .or_else(|| offered.first().filter(|_| offered.len() == 1))
        .copied()
}

pub fn trial(
    doc: &Document,
    set: &Connectors,
    replaces: SlotId,
    candidate: SlotId,
) -> Result<Trial, Error> {
    trial_with(doc, set, replaces, candidate, None)
}

pub fn trial_through(
    doc: &Document,
    set: &Connectors,
    replaces: SlotId,
    candidate: SlotId,
    adapter: SlotId,
) -> Result<Trial, Error> {
    trial_with(doc, set, replaces, candidate, Some(adapter))
}

fn trial_with(
    doc: &Document,
    set: &Connectors,
    replaces: SlotId,
    candidate: SlotId,
    through: Option<SlotId>,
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
    let adapter = match through {
        None => None,
        Some(slot) => {
            if slot == replaces || slot == candidate {
                return Err(Error::Refused(
                    "the adapter is a part of its own, not the replaced placement or the candidate"
                        .to_owned(),
                ));
            }
            let stated = set.adapter_of(design(slot)?).ok_or_else(|| {
                Error::Refused(format!(
                    "placement {slot}'s design is not an adapter: state its mass, losses, delay \
                     and failure modes first"
                ))
            })?;
            let side = |name: &str| {
                set.connector(stated.design, name).ok_or_else(|| {
                    Error::Refused(format!("the adapter's design has no connector {name}"))
                })
            };
            Some((slot, stated, side(&stated.host_side)?, side(&stated.candidate_side)?))
        }
    };
    let matings = set.matings_of(replaces);
    if matings.is_empty() {
        return Err(Error::Refused(format!(
            "placement {replaces} is plugged into no host connector, so there is nothing to try a \
             candidate against: define its connector with the host it mates with first"
        )));
    }
    let offered = set.of(candidate_design);
    let mut conditions = Vec::new();
    let mut hosts: Vec<SlotId> = Vec::new();
    let mut seen: Option<Connector> = None;
    for mating in &matings {
        if !hosts.contains(&mating.host) {
            hosts.push(mating.host);
        }
        let host = set
            .connector(design(mating.host)?, &mating.host_connector)
            .ok_or_else(|| {
                Error::Refused(format!(
                    "placement {}'s design no longer has connector {}",
                    mating.host, mating.host_connector
                ))
            })?;
        match (chosen(&offered, &mating.connector), &adapter) {
            (Some(plug), None) => conditions.extend(matching::compare_connectors(
                mating.host,
                host,
                candidate,
                plug,
            )),
            (Some(plug), Some((slot, stated, host_side, candidate_side))) => {
                let carried = matching::through(stated, host_side, plug);
                conditions.extend(matching::compare_connectors(
                    mating.host,
                    host,
                    *slot,
                    &carried,
                ));
                for mut condition in matching::compare_connectors(
                    *slot,
                    &matching::mating_end(candidate_side),
                    candidate,
                    &matching::mating_end(plug),
                ) {
                    condition.what = format!("adapter {}: {}", candidate_side.name, condition.what);
                    conditions.push(condition);
                }
                seen = Some(carried);
            }
            (None, _) => conditions.push(Condition {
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
                layer: Some(Layer::Physical),
            }),
        }
    }
    if let Some((slot, stated, host_side, _)) = &adapter
        && !stated.failure_modes.is_empty()
    {
        conditions.push(Condition {
            what: "adapter failure modes".to_owned(),
            verdict: Verdict::Unverified,
            host: End::at(*slot, host_side, None),
            candidate: End {
                occurrence: candidate,
                connector: String::new(),
                contact: None,
                port: None,
                role: None,
            },
            detail: format!(
                "the adapter can fail by {}; this comparison verifies none of them",
                stated.failure_modes.join(", ")
            ),
            layer: Some(Layer::Physical),
        });
    }
    for mating in set.matings.iter().filter(|m| m.host == replaces) {
        if mating.occurrence == candidate || Some(mating.occurrence) == through {
            continue;
        }
        let prefix = |what: &str| format!("occupant on {}: {what}", mating.host_connector);
        let dependent = design(mating.occurrence)?;
        let plug = set.connector(dependent, &mating.connector);
        match (set.connector(candidate_design, &mating.host_connector), plug) {
            (Some(new_host), Some(plug)) => {
                for mut condition in
                    matching::compare_connectors(candidate, new_host, mating.occurrence, plug)
                {
                    condition.what = prefix(&condition.what);
                    conditions.push(condition);
                }
            }
            (new_host, _) => conditions.push(Condition {
                what: prefix("connector"),
                verdict: if new_host.is_none() {
                    Verdict::Violated
                } else {
                    Verdict::Unverified
                },
                host: End {
                    occurrence: candidate,
                    connector: mating.host_connector.clone(),
                    contact: None,
                    port: None,
                    role: None,
                },
                candidate: End {
                    occurrence: mating.occurrence,
                    connector: mating.connector.clone(),
                    contact: None,
                    port: None,
                    role: None,
                },
                detail: if new_host.is_none() {
                    format!(
                        "the candidate has no connector {} for the placement plugged into it",
                        mating.host_connector
                    )
                } else {
                    format!(
                        "the occupant's connector {} is not defined, so what it needs is unknown",
                        mating.connector
                    )
                },
                layer: Some(Layer::Physical),
            }),
        }
    }
    let mut skip = vec![candidate];
    skip.extend(through);
    let swap = matching::Swap {
        replaces,
        skip,
        occupant: through.unwrap_or(candidate),
        design: candidate_design,
        plug: seen.as_ref(),
    };
    let mut budgets = Vec::new();
    for host in hosts {
        for check in matching::budgets_with(doc, set, host, Some(&swap)) {
            conditions.push(check.condition(swap.occupant));
            budgets.push(check);
        }
    }
    let lost = matching::lost(&conditions, &budgets, through, candidate, &offered);
    Ok(Trial {
        replaces,
        candidate,
        candidate_design,
        through,
        conditions,
        lost,
    })
}

fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.split(';').map(str::trim).filter(|e| !e.is_empty())
}

fn triple(tokens: &[&str]) -> Option<[Exact; 3]> {
    let [x, y, z] = tokens else {
        return None;
    };
    Some([
        Exact(parse_decimal(x)?),
        Exact(parse_decimal(y)?),
        Exact(parse_decimal(z)?),
    ])
}

fn parse_limit<'a, I: Iterator<Item = &'a str>>(
    stated: &str,
    tokens: &mut std::iter::Peekable<I>,
    evidence: &Evidence,
) -> Result<Limit, String> {
    if stated.starts_with("range=") {
        return Err(format!(
            "{stated:?} follows no limit; write quantity=value unit range=min..max"
        ));
    }
    let Some((quantity, value)) = stated.split_once('=') else {
        return Err(format!(
            "{stated:?} is not a limit; write quantity=value unit range=min..max"
        ));
    };
    let value = parse_decimal(value).ok_or_else(|| format!("{value:?} is not an exact value"))?;
    let unit = tokens
        .next()
        .filter(|unit| !unit.contains('='))
        .ok_or_else(|| format!("{stated} has no unit"))?;
    let range = match tokens.peek() {
        Some(next) if next.starts_with("range=") => tokens.next().unwrap_or_default(),
        _ => {
            return Err(format!(
                "{stated} {unit} states no range; write range=min..max after its unit"
            ));
        }
    };
    let typed = &range["range=".len()..];
    let range = Range::parse(typed)
        .ok_or_else(|| format!("{typed:?} is not a range; write min..max, as 0..2.00"))?;
    Ok(Limit {
        quantity: quantity.to_owned(),
        value: Exact(value),
        unit: unit.to_owned(),
        range: Some(range),
        evidence: evidence.clone(),
    })
}

pub fn parse_contacts(text: &str, evidence: &Evidence) -> Result<Vec<Contact>, Error> {
    let mut contacts = Vec::new();
    for entry in entries(text) {
        let refuse = |why: String| Error::Refused(format!("contact {entry:?}: {why}"));
        let mut tokens = entry.split_whitespace().peekable();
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
        let mut order = None;
        let mut protocol = None;
        let mut limits = Vec::new();
        while let Some(stated) = tokens.next() {
            if let Some(spoken) = stated.strip_prefix("protocol=") {
                if protocol.is_some() {
                    return Err(refuse("states its protocol twice".to_owned()));
                }
                protocol = Some(Protocol::parse(spoken).ok_or_else(|| {
                    refuse(format!(
                        "{spoken:?} is not a protocol; write protocol=name/first..last, as \
                         protocol=i2c/3..6"
                    ))
                })?);
                continue;
            }
            if let Some(stage) = stated.strip_prefix("order=") {
                if order.is_some() {
                    return Err(refuse("states its mating order twice".to_owned()));
                }
                order = Some(
                    stage
                        .parse::<u32>()
                        .ok()
                        .filter(|n| *n >= 1)
                        .ok_or_else(|| refuse(format!("{stage:?} is not a mating order from 1")))?,
                );
                continue;
            }
            limits.push(parse_limit(stated, &mut tokens, evidence).map_err(refuse)?);
        }
        contacts.push(Contact {
            number,
            port: port.to_owned(),
            role,
            order,
            protocol,
            limits,
        });
    }
    contacts.sort_by_key(|c| c.number);
    Ok(contacts)
}

pub fn parse_limits(text: &str, evidence: &Evidence) -> Result<Vec<Limit>, Error> {
    let mut tokens = text.split_whitespace().peekable();
    let mut limits = Vec::new();
    while let Some(stated) = tokens.next() {
        limits.push(
            parse_limit(stated, &mut tokens, evidence)
                .map_err(|why| Error::Refused(format!("connector limits: {why}")))?,
        );
    }
    Ok(limits)
}

pub fn parse_capabilities(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn parse_fastenings(text: &str) -> Result<Vec<Fastening>, Error> {
    entries(text)
        .map(|entry| {
            let refuse = || {
                Error::Refused(format!(
                    "fastening {entry:?}: write <name> at x y z along dx dy dz, in metres"
                ))
            };
            let tokens: Vec<&str> = entry.split_whitespace().collect();
            let at = tokens.iter().position(|t| *t == "at").ok_or_else(refuse)?;
            if at == 0 || tokens.len() != at + 8 || tokens[at + 4] != "along" {
                return Err(refuse());
            }
            Ok(Fastening {
                name: tokens[..at].join(" "),
                at: triple(&tokens[at + 1..at + 4]).ok_or_else(refuse)?,
                axis: triple(&tokens[at + 5..]).ok_or_else(refuse)?,
            })
        })
        .collect()
}

pub fn parse_blocks(text: &str) -> Result<Vec<Block>, Error> {
    entries(text)
        .map(|entry| {
            let refuse = || {
                Error::Refused(format!(
                    "volume {entry:?}: write x y z to x y z, the lowest corner then the highest, \
                     in metres"
                ))
            };
            let tokens: Vec<&str> = entry.split_whitespace().collect();
            if tokens.len() != 7 || tokens[3] != "to" {
                return Err(refuse());
            }
            Ok(Block {
                min: triple(&tokens[..3]).ok_or_else(refuse)?,
                max: triple(&tokens[4..]).ok_or_else(refuse)?,
            })
        })
        .collect()
}

pub fn parse_loads(text: &str, evidence: &Evidence) -> Result<Vec<Load>, Error> {
    entries(text)
        .map(|entry| {
            let refuse = |why: String| Error::Refused(format!("load {entry:?}: {why}"));
            let words: Vec<&str> = entry.split_whitespace().collect();
            if words.len() < 4 {
                return Err(refuse(
                    "write dx dy dz quantity=value unit range=min..max".to_owned(),
                ));
            }
            let along = triple(&words[..3])
                .ok_or_else(|| refuse("its direction is three exact numbers".to_owned()))?;
            let mut tokens = words[3..].iter().copied().peekable();
            let stated = tokens.next().unwrap_or_default();
            let limit = parse_limit(stated, &mut tokens, evidence).map_err(refuse)?;
            if let Some(extra) = tokens.next() {
                return Err(refuse(format!("{extra:?} follows its limit; one limit per load")));
            }
            Ok(Load { along, limit })
        })
        .collect()
}

pub fn parse_motion(text: &str) -> Result<Vec<Motion>, Error> {
    entries(text)
        .map(|entry| {
            let refuse = || {
                Error::Refused(format!(
                    "motion {entry:?}: write slide or turn, an axis dx dy dz and min..max, metres \
                     for a slide and degrees for a turn"
                ))
            };
            let tokens: Vec<&str> = entry.split_whitespace().collect();
            let [freedom, x, y, z, range] = tokens[..] else {
                return Err(refuse());
            };
            Ok(Motion {
                freedom: Freedom::parse(freedom).ok_or_else(refuse)?,
                axis: triple(&[x, y, z]).ok_or_else(refuse)?,
                range: Range::parse(range).ok_or_else(refuse)?,
            })
        })
        .collect()
}

fn unranged(connector: &Connector) -> Option<String> {
    for contact in &connector.contacts {
        if let Some(limit) = contact.limits.iter().find(|l| l.range.is_none()) {
            return Some(format!("contact {}'s {}", contact.number, limit.quantity));
        }
    }
    if let Some(limit) = connector.terms.limits.iter().find(|l| l.range.is_none()) {
        return Some(format!("the connector's {}", limit.quantity));
    }
    connector
        .mechanics
        .loads
        .iter()
        .find(|l| l.limit.range.is_none())
        .map(|l| format!("the {} load along {}", l.limit.quantity, point(&l.along)))
}

fn adapter_problem(adapter: &Adapter) -> Option<String> {
    if !valid_text(&adapter.host_side) || !valid_text(&adapter.candidate_side) {
        return Some("it names the connector it plugs into the host with and the one it takes the \
                     candidate on"
            .to_owned());
    }
    if adapter.host_side == adapter.candidate_side {
        return Some("it plugs in and takes the candidate on two different connectors".to_owned());
    }
    let quantity = |limit: &Limit, wanted: &str| {
        if limit.quantity == wanted {
            limit_problem(limit)
        } else {
            Some(format!("its {wanted} is stated as {}", limit.quantity))
        }
    };
    if let Some(why) = quantity(&adapter.mass, "mass") {
        return Some(why);
    }
    if let Some(delay) = &adapter.delay
        && let Some(why) = quantity(delay, "delay")
    {
        return Some(why);
    }
    if adapter.losses.len() > ADAPTER_LOSSES.len() {
        return Some("it states at most a drop, a current and a power".to_owned());
    }
    for (i, loss) in adapter.losses.iter().enumerate() {
        if !ADAPTER_LOSSES.contains(&loss.quantity.as_str()) {
            return Some(format!(
                "{} is not a loss it can state; one of {}",
                loss.quantity,
                ADAPTER_LOSSES.join(", ")
            ));
        }
        if let Some(why) = limit_problem(loss) {
            return Some(why);
        }
        if adapter.losses[..i].iter().any(|l| l.quantity == loss.quantity) {
            return Some(format!("it states its {} twice", loss.quantity));
        }
    }
    if adapter.failure_modes.len() > MAX_CAPABILITIES {
        return Some(format!("it states more than {MAX_CAPABILITIES} failure modes"));
    }
    for (i, mode) in adapter.failure_modes.iter().enumerate() {
        if !valid_text(mode) {
            return Some("every failure mode is named".to_owned());
        }
        if adapter.failure_modes[..i].contains(mode) {
            return Some(format!("it states the failure mode {mode} twice"));
        }
    }
    None
}

fn budget_problem(budget: &Budget) -> Option<String> {
    if !valid_text(&budget.port) {
        return Some("it names the host port it is on".to_owned());
    }
    if let Some(why) = limit_problem(&budget.limit) {
        return Some(why);
    }
    if rule(&budget.limit.quantity) != Some(Rule::Demand) {
        return Some(format!(
            "{} is not a quantity occupants add up; a shared budget is of current, power or \
             bandwidth",
            budget.limit.quantity
        ));
    }
    None
}

fn terms_problem(terms: &Terms) -> Option<String> {
    if terms.limits.len() > MAX_LIMITS {
        return Some("a connector states at most eight conditions of its own".to_owned());
    }
    for (i, limit) in terms.limits.iter().enumerate() {
        if let Some(why) = limit_problem(limit) {
            return Some(format!("its conditions: {why}"));
        }
        if terms.limits[..i]
            .iter()
            .any(|l| l.quantity == limit.quantity)
        {
            return Some(format!("it states {} twice", limit.quantity));
        }
    }
    for (what, list) in [("offers", &terms.offers), ("requires", &terms.requires)] {
        if list.len() > MAX_CAPABILITIES {
            return Some(format!("it {what} more than {MAX_CAPABILITIES} capabilities"));
        }
        for (i, capability) in list.iter().enumerate() {
            if !valid_text(capability) {
                return Some(format!("every capability it {what} is named"));
            }
            if list[..i].contains(capability) {
                return Some(format!("it {what} {capability} twice"));
            }
        }
    }
    None
}

fn nonzero(v: &[Exact; 3]) -> bool {
    v.iter().any(|e| e.0.mantissa != 0)
}

fn limit_problem(limit: &Limit) -> Option<String> {
    if !valid_text(&limit.quantity)
        || !valid_text(&limit.unit)
        || !valid_text(&limit.evidence.source)
        || limit.evidence.revision == 0
    {
        return Some(
            "every limit names its quantity, its unit and its evidence, the source and its \
             revision from 1"
                .to_owned(),
        );
    }
    if matches!(limit.quantity.as_str(), "order" | "range") {
        return Some(format!(
            "{} names a part of the description, not a limit",
            limit.quantity
        ));
    }
    let range = limit.range?;
    if !range.ordered() {
        return Some(format!(
            "the range of {} runs from {} down to {}",
            limit.quantity, range.min.0, range.max.0
        ));
    }
    if !range.holds(limit.value.0) {
        return Some(format!(
            "{} {} {} lies outside its range {} to {} {}",
            limit.quantity, limit.value.0, limit.unit, range.min.0, range.max.0, limit.unit
        ));
    }
    None
}

fn mechanics_problem(m: &Mechanics) -> Option<String> {
    for (what, len) in [
        ("fastening points", m.fastenings.len()),
        ("occupied blocks", m.occupied.len()),
        ("removal blocks", m.removal.len()),
        ("loads", m.loads.len()),
        ("motions", m.motion.len()),
    ] {
        if len > MAX_MECHANICS {
            return Some(format!("it states more than {MAX_MECHANICS} {what}"));
        }
    }
    for (i, f) in m.fastenings.iter().enumerate() {
        if !valid_text(&f.name) {
            return Some("every fastening point is named".to_owned());
        }
        if m.fastenings[..i].iter().any(|g| g.name == f.name) {
            return Some(format!("fastening {} is named twice", f.name));
        }
        if !nonzero(&f.axis) {
            return Some(format!("fastening {} holds along no direction", f.name));
        }
    }
    for (what, blocks) in [("occupied", &m.occupied), ("removal", &m.removal)] {
        if let Some((i, block)) = blocks.iter().enumerate().find(|(_, b)| !b.solid()) {
            return Some(format!(
                "{what} block {} runs from {} to {}: its lowest corner is below its highest on \
                 every axis",
                i + 1,
                point(&block.min),
                point(&block.max)
            ));
        }
    }
    for (i, load) in m.loads.iter().enumerate() {
        if !nonzero(&load.along) {
            return Some(format!("the {} load acts along no direction", load.limit.quantity));
        }
        if let Some(why) = limit_problem(&load.limit) {
            return Some(format!("the load along {}: {why}", point(&load.along)));
        }
        if m.loads[..i]
            .iter()
            .any(|l| l.along == load.along && l.limit.quantity == load.limit.quantity)
        {
            return Some(format!(
                "{} along {} is stated twice",
                load.limit.quantity,
                point(&load.along)
            ));
        }
    }
    let zero = Decimal {
        mantissa: 0,
        scale: 0,
    };
    for (i, motion) in m.motion.iter().enumerate() {
        let what = format!(
            "the {} {} {}",
            motion.freedom.word(),
            if motion.freedom == Freedom::Slide {
                "along"
            } else {
                "about"
            },
            point(&motion.axis)
        );
        if !nonzero(&motion.axis) {
            return Some(format!("a {} has no axis", motion.freedom.word()));
        }
        if compare(motion.range.min.0, motion.range.max.0) != Ordering::Less {
            return Some(format!(
                "{what} runs from {} to {}, which permits no motion",
                motion.range.min.0, motion.range.max.0
            ));
        }
        if !motion.range.holds(zero) {
            return Some(format!(
                "{what} runs from {} to {} {} and leaves out the mated position, 0",
                motion.range.min.0,
                motion.range.max.0,
                motion.freedom.unit()
            ));
        }
        if m.motion[..i]
            .iter()
            .any(|n| n.freedom == motion.freedom && n.axis == motion.axis)
        {
            return Some(format!("{what} is stated twice"));
        }
    }
    None
}

fn envelope_problem(envelope: &Envelope) -> Option<String> {
    let block = Block {
        min: envelope.min,
        max: envelope.max,
    };
    if !block.solid() {
        return Some(format!(
            "it runs from {} to {}: its lowest corner is below its highest on every axis",
            point(&envelope.min),
            point(&envelope.max)
        ));
    }
    if !valid_text(&envelope.evidence.source) || envelope.evidence.revision == 0 {
        return Some(
            "it names its evidence, the measurement or drawing and its revision from 1".to_owned(),
        );
    }
    None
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
        if let Some(protocol) = &contact.protocol
            && (!valid_text(&protocol.name) || protocol.first > protocol.last)
        {
            return Err(named(&format!(
                "contact {}: a protocol is named and its revisions run upwards",
                contact.number
            )));
        }
        for (j, limit) in contact.limits.iter().enumerate() {
            if let Some(why) = limit_problem(limit) {
                return Err(named(&format!("contact {}: {why}", contact.number)));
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
    let stated = connector.contacts.iter().filter(|c| c.order.is_some()).count();
    if stated > 0 {
        if stated < connector.contacts.len() {
            return Err(named(
                "either every contact states when it mates or none does",
            ));
        }
        let last = connector
            .contacts
            .iter()
            .filter_map(|c| c.order)
            .max()
            .unwrap_or(0);
        if let Some(stage) =
            (1..=last).find(|stage| !connector.contacts.iter().any(|c| c.order == Some(*stage)))
        {
            return Err(named(&format!(
                "its mating orders run from 1 without a gap, and no contact mates at {stage}"
            )));
        }
        if connector.contacts.iter().any(|c| c.order == Some(0)) {
            return Err(named("its mating orders count from 1"));
        }
    }
    if let Some(why) = mechanics_problem(&connector.mechanics) {
        return Err(named(&why));
    }
    if let Some(why) = terms_problem(&connector.terms) {
        return Err(named(&why));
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

fn refusal(error: Error) -> Error {
    match error {
        Error::Unsupported { reason, .. } => Error::Refused(reason),
        other => other,
    }
}
