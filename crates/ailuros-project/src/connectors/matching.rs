//! Matching a candidate's connector with the host connector it would plug into, and adding up
//! what every occupant of a host draws on the budgets the host shares (02).
//!
//! **What is matched.** Gender and key; supply and return, and that a return makes no later than
//! a supply on every side that states its contact order; the direction of every contact
//! ([`Role::takes`]); every limit the candidate states against the host's limit of the same
//! quantity at the same contact, and every window the host applies that the candidate states
//! nothing about; the protocol and revisions both sides speak; the conditions of the whole
//! connector (the temperature at the slot against the temperature the candidate allows); and the
//! capabilities the candidate requires against those the host offers.
//!
//! **How a quantity is compared** ([`rule`]). Current, power and bandwidth are *demands*: the
//! candidate's highest draw (its value, or the top of its range when higher) against what the
//! host rates. Voltage, temperature, timing and frequency are *windows*: everything the host
//! applies, its whole range, must lie within the range the candidate allows. A quantity with no
//! rule is unverified, never assumed to match. Units are compared in their base: `250 mA` is
//! `0.250 A` ([`in_base`]); units of different bases are not compared and leave the condition
//! unverified.
//!
//! **Physical connections and messages** ([`Layer`]). Gender, key, supply, return, contact order,
//! currents, voltages, temperatures and terminals are physical connections. The direction of a
//! signal or stream, its protocol, timing, bandwidth and the capabilities a host offers are
//! messages: they ride on a physical connection and can fail while the metal mates.
//!
//! **Shared budgets** ([`shared_budgets`]). A host design's [`Budget`] on a port is shared by
//! every occupant plugged into any of its connectors: each occupant's draw on the contact that
//! mates with a host contact carrying the port adds up against the budget. An occupant whose draw
//! is not rated leaves the total unknown, never zero; a contact left unused draws nothing.

use std::cmp::Ordering;

use lince_scene::doc::behavior::compare;
use lince_scene::doc::{Decimal, Document};
use lince_scene::ids::{RevisionId, SlotId};
use serde::{Deserialize, Serialize};

use super::{Budget, Condition, Connector, Connectors, Contact, End, Limit, Role, Verdict, chosen};
use crate::Error;

/// Whether a condition is about a physical connection or a message it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    Physical,
    Message,
}

impl Layer {
    /// Its name, in lower case.
    pub fn word(self) -> &'static str {
        match self {
            Layer::Physical => "physical",
            Layer::Message => "message",
        }
    }
}

/// How a quantity is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// What occupants draw against what the host rates; occupants add up.
    Demand,
    /// The host's whole range must lie within the range the candidate allows.
    Window,
}

/// The rule that compares `quantity`, if one does.
pub fn rule(quantity: &str) -> Option<Rule> {
    match quantity {
        "current" | "power" | "bandwidth" => Some(Rule::Demand),
        "voltage" | "temperature" | "timing" | "frequency" => Some(Rule::Window),
        _ => None,
    }
}

/// Whether a limit of `quantity` is about a message rather than a physical connection.
pub fn layer_of(quantity: &str) -> Layer {
    match quantity {
        "bandwidth" | "timing" | "frequency" => Layer::Message,
        _ => Layer::Physical,
    }
}

/// Whether a contact of `role` carries messages: a signal, a stream or a programmable pin.
fn carries_messages(role: Role) -> bool {
    matches!(
        role,
        Role::SignalIn | Role::SignalOut | Role::StreamIn | Role::StreamOut | Role::Gpio
    )
}

/// The SI prefixes a unit may carry, with their powers of ten.
const PREFIXES: [(&str, i32); 8] = [
    ("G", 9),
    ("M", 6),
    ("k", 3),
    ("m", -3),
    ("µ", -6),
    ("u", -6),
    ("n", -9),
    ("p", -12),
];
/// The units a prefix may stand before.
const BASES: [&str; 11] = [
    "A", "V", "W", "Hz", "s", "bit/s", "B/s", "N", "N·m", "m", "Ω",
];

/// `value` in `unit`, in the unit's base: `250 mA` is `0.250 A`, `2 kHz` is `2000 Hz`. A unit
/// with no prefix this knows is its own base. `None` when the value cannot be held exactly.
pub fn in_base(value: Decimal, unit: &str) -> Option<(Decimal, &str)> {
    if BASES.contains(&unit) {
        return Some((value, unit));
    }
    for (prefix, power) in PREFIXES {
        if let Some(base) = unit.strip_prefix(prefix)
            && BASES.contains(&base)
        {
            return Some((scaled(value, power)?, base));
        }
    }
    Some((value, unit))
}

/// `value × 10^power`, exactly.
fn scaled(value: Decimal, power: i32) -> Option<Decimal> {
    if power >= 0 {
        let factor = 10i128.checked_pow(u32::try_from(power).ok()?)?;
        Some(Decimal {
            mantissa: value.mantissa.checked_mul(factor)?,
            scale: value.scale,
        })
    } else {
        let scale = value.scale.checked_add(u8::try_from(-power).ok()?)?;
        (scale <= lince_scene::doc::MAX_SCALE).then_some(Decimal {
            mantissa: value.mantissa,
            scale,
        })
    }
}

/// `a` and `b` on one scale.
fn aligned(a: Decimal, b: Decimal) -> Option<(i128, i128, u8)> {
    let scale = a.scale.max(b.scale);
    Some((a.rescale(scale)?.mantissa, b.rescale(scale)?.mantissa, scale))
}

/// `a + b`, exactly.
pub(crate) fn plus(a: Decimal, b: Decimal) -> Option<Decimal> {
    let (a, b, scale) = aligned(a, b)?;
    Some(Decimal {
        mantissa: a.checked_add(b)?,
        scale,
    })
}

/// `a − b`, exactly.
pub(crate) fn minus(a: Decimal, b: Decimal) -> Option<Decimal> {
    let (a, b, scale) = aligned(a, b)?;
    Some(Decimal {
        mantissa: a.checked_sub(b)?,
        scale,
    })
}

/// The larger of two values.
fn larger(a: Decimal, b: Decimal) -> Decimal {
    if compare(a, b) == Ordering::Less { b } else { a }
}

/// A limit's figures in its unit's base.
struct Based<'a> {
    value: Decimal,
    min: Option<Decimal>,
    max: Option<Decimal>,
    unit: &'a str,
}

impl Based<'_> {
    /// The most it states: the top of its range, or its value when that is higher.
    fn highest(&self) -> Decimal {
        self.max.map_or(self.value, |max| larger(max, self.value))
    }
}

fn based(limit: &Limit) -> Option<Based<'_>> {
    let (value, unit) = in_base(limit.value.0, &limit.unit)?;
    let (min, max) = match limit.range {
        Some(range) => (
            Some(in_base(range.min.0, &limit.unit)?.0),
            Some(in_base(range.max.0, &limit.unit)?.0),
        ),
        None => (None, None),
    };
    Some(Based {
        value,
        min,
        max,
        unit,
    })
}

/// How `need` (the candidate's) compares with `offer` (the host's), both of `quantity`.
fn judge(quantity: &str, offer: &Limit, need: &Limit) -> (Verdict, String) {
    let (Some(host), Some(candidate)) = (based(offer), based(need)) else {
        return (
            Verdict::Unverified,
            format!("the host states {offer} and the candidate {need}; they cannot be held exactly"),
        );
    };
    if host.unit != candidate.unit {
        return (
            Verdict::Unverified,
            format!(
                "the host states {offer} and the candidate {need}; {} and {} are not compared",
                offer.unit, need.unit
            ),
        );
    }
    match rule(quantity) {
        Some(Rule::Demand) => {
            let draw = candidate.highest();
            if compare(draw, host.value) == Ordering::Greater {
                // The excess in the unit both typed, or in the base when they typed two.
                let typed_highest = need
                    .range
                    .map_or(need.value.0, |range| larger(range.max.0, need.value.0));
                let (more, unit) = if offer.unit == need.unit {
                    (minus(typed_highest, offer.value.0), offer.unit.as_str())
                } else {
                    (minus(draw, host.value), host.unit)
                };
                let more = more.map_or_else(|| "?".to_owned(), |d| d.to_string());
                (
                    Verdict::Violated,
                    format!(
                        "the candidate draws {need}, {more} {unit} more than the host supplies: \
                         {offer}"
                    ),
                )
            } else {
                (Verdict::Met, format!("the candidate draws {need} of {offer}"))
            }
        }
        Some(Rule::Window) => {
            // Everything the host applies, against what the candidate allows. A candidate
            // limit written before ranges allows up to its value.
            let (low, high) = (host.min.unwrap_or(host.value), host.max.unwrap_or(host.value));
            let allowed_high = candidate.max.unwrap_or(candidate.value);
            if let Some(allowed_low) = candidate.min
                && compare(low, allowed_low) == Ordering::Less
            {
                return (
                    Verdict::Violated,
                    format!("the host applies {offer}, below the candidate's {need}"),
                );
            }
            if compare(high, allowed_high) == Ordering::Greater {
                return (
                    Verdict::Violated,
                    format!("the host applies {offer}, above the candidate's {need}"),
                );
            }
            (
                Verdict::Met,
                format!("the host applies {offer} within the candidate's {need}"),
            )
        }
        None => (
            Verdict::Unverified,
            format!("no rule compares {quantity}: host {offer}, candidate {need}"),
        ),
    }
}

/// The first supply of `connector` that makes before any return, as (contact, its order, the
/// earliest return's order), when its contact order is stated.
fn supply_before_return(connector: &Connector) -> Option<(u32, u32, Option<u32>)> {
    let first_return = connector
        .contacts
        .iter()
        .filter(|c| c.role == Role::Return)
        .filter_map(|c| c.order)
        .min();
    connector
        .contacts
        .iter()
        .filter(|c| c.role == Role::Supply)
        .find_map(|supply| {
            let order = supply.order?;
            match first_return {
                Some(r) if r <= order => None,
                _ => Some((supply.number, order, first_return)),
            }
        })
}

/// Whether `connector` states its contact order and carries a supply.
fn states_order(connector: &Connector) -> bool {
    connector.contacts.iter().any(|c| c.order.is_some())
        && connector.contacts.iter().any(|c| c.role == Role::Supply)
}

/// The conditions of plugging `plug` (the candidate's, at `plug_at`) into `host` (at `host_at`).
pub(super) fn compare_connectors(
    host_at: SlotId,
    host: &Connector,
    plug_at: SlotId,
    plug: &Connector,
) -> Vec<Condition> {
    let mut out = Vec::new();
    let mut push = |what: String,
                    verdict,
                    layer,
                    h: Option<u32>,
                    c: Option<u32>,
                    detail: String| {
        out.push(Condition {
            what,
            verdict,
            host: End::at(host_at, host, h),
            candidate: End::at(plug_at, plug, c),
            detail,
            layer: Some(layer),
        })
    };
    let physical = Layer::Physical;
    // The two halves.
    if host.gender == plug.gender {
        push(
            "gender".to_owned(),
            Verdict::Violated,
            physical,
            None,
            None,
            format!("both are {}s, which cannot mate", host.gender.word()),
        );
    } else {
        push(
            "gender".to_owned(),
            Verdict::Met,
            physical,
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
        physical,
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
                physical,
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
                physical,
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
                physical,
                Some(h.number),
                Some(supply.number),
                format!(
                    "the candidate draws supply on contact {} and returns it on no contact",
                    supply.number
                ),
            ),
        }
    }
    // The contact order: on every side that states it, a return makes no later than a supply.
    if states_order(host) || states_order(plug) {
        let early = |c: &Connector| states_order(c).then(|| supply_before_return(c)).flatten();
        let words = |side: &str, (n, order, first): (u32, u32, Option<u32>)| match first {
            Some(r) => format!(
                "the {side}'s supply on contact {n} makes at order {order}, before its first \
                 return at order {r}"
            ),
            None => format!(
                "the {side}'s supply on contact {n} makes at order {order} and no return states \
                 when it makes"
            ),
        };
        match (early(host), early(plug)) {
            (Some(found), _) => push(
                "contact order".to_owned(),
                Verdict::Violated,
                physical,
                Some(found.0),
                None,
                words("host", found),
            ),
            (None, Some(found)) => push(
                "contact order".to_owned(),
                Verdict::Violated,
                physical,
                None,
                Some(found.0),
                words("candidate", found),
            ),
            (None, None) => push(
                "contact order".to_owned(),
                Verdict::Met,
                physical,
                None,
                None,
                format!(
                    "a return makes no later than every supply on the {} that state{} the order",
                    match (states_order(host), states_order(plug)) {
                        (true, true) => "host and the candidate",
                        (true, false) => "host",
                        _ => "candidate",
                    },
                    if states_order(host) && states_order(plug) {
                        ""
                    } else {
                        "s"
                    }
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
            physical,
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
            physical,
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
        // A signal's or stream's direction is a message; what a supply, return, terminal or
        // shield meets is a physical connection.
        let layer = if carries_messages(h.role) && (carries_messages(c.role) || c.role == Role::Unused)
        {
            Layer::Message
        } else {
            Layer::Physical
        };
        push(
            format!("contact {}", h.number),
            verdict,
            layer,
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
    // The limits and protocol of every contact pair that mates.
    for (h, c) in pairs.iter().filter(|(h, c)| h.role.takes(c.role)) {
        let at = (Some(h.number), Some(c.number));
        if c.role == Role::Supply && !c.limits.iter().any(|l| l.quantity == "current") {
            push(
                format!("current on contact {}", h.number),
                Verdict::Unverified,
                physical,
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
            let layer = layer_of(&need.quantity);
            let Some(offer) = h.limits.iter().find(|l| l.quantity == need.quantity) else {
                push(
                    what,
                    Verdict::Unverified,
                    layer,
                    at.0,
                    at.1,
                    format!(
                        "the candidate states {need}; the host states no {} there",
                        need.quantity
                    ),
                );
                continue;
            };
            let (verdict, detail) = judge(&need.quantity, offer, need);
            push(what, verdict, layer, at.0, at.1, detail);
        }
        // A window the host applies that the candidate says nothing about is unknown.
        for offer in h.limits.iter().filter(|l| {
            rule(&l.quantity) == Some(Rule::Window)
                && !c.limits.iter().any(|need| need.quantity == l.quantity)
                && c.role != Role::Unused
        }) {
            push(
                format!("{} on contact {}", offer.quantity, h.number),
                Verdict::Unverified,
                layer_of(&offer.quantity),
                at.0,
                at.1,
                format!(
                    "the host applies {offer}; the candidate states no {} it allows there",
                    offer.quantity
                ),
            );
        }
        // The protocol and its revisions.
        let what = format!("protocol on contact {}", h.number);
        match (&h.protocol, &c.protocol) {
            (None, None) => {}
            (Some(spoken), None) => push(
                what,
                Verdict::Unverified,
                Layer::Message,
                at.0,
                at.1,
                format!(
                    "the host speaks {}; the candidate states no protocol there",
                    spoken.describe()
                ),
            ),
            (None, Some(spoken)) => push(
                what,
                Verdict::Unverified,
                Layer::Message,
                at.0,
                at.1,
                format!(
                    "the candidate speaks {}; the host states no protocol there",
                    spoken.describe()
                ),
            ),
            (Some(host_speaks), Some(candidate_speaks)) => {
                let (verdict, detail) = if host_speaks.name != candidate_speaks.name {
                    (
                        Verdict::Violated,
                        format!(
                            "the host speaks {} and the candidate {}",
                            host_speaks.describe(),
                            candidate_speaks.describe()
                        ),
                    )
                } else {
                    let first = host_speaks.first.max(candidate_speaks.first);
                    let last = host_speaks.last.min(candidate_speaks.last);
                    if first <= last {
                        (
                            Verdict::Met,
                            format!(
                                "both speak {} revision {last}: the host {} and the candidate {}",
                                host_speaks.name,
                                host_speaks.describe(),
                                candidate_speaks.describe()
                            ),
                        )
                    } else {
                        (
                            Verdict::Violated,
                            format!(
                                "no revision is common: the host speaks {} and the candidate {}",
                                host_speaks.describe(),
                                candidate_speaks.describe()
                            ),
                        )
                    }
                };
                push(what, verdict, Layer::Message, at.0, at.1, detail);
            }
        }
    }
    // The conditions of the whole connector: the temperature at the slot, and the rest.
    for need in &plug.terms.limits {
        let what = format!("{} at the connector", need.quantity);
        let layer = layer_of(&need.quantity);
        match host.terms.limits.iter().find(|l| l.quantity == need.quantity) {
            Some(offer) => {
                let (verdict, detail) = judge(&need.quantity, offer, need);
                push(what, verdict, layer, None, None, detail);
            }
            None => push(
                what,
                Verdict::Unverified,
                layer,
                None,
                None,
                format!(
                    "the candidate states {need}; the host states no {} at its connector",
                    need.quantity
                ),
            ),
        }
    }
    for offer in host.terms.limits.iter().filter(|l| {
        rule(&l.quantity) == Some(Rule::Window)
            && !plug.terms.limits.iter().any(|need| need.quantity == l.quantity)
    }) {
        push(
            format!("{} at the connector", offer.quantity),
            Verdict::Unverified,
            layer_of(&offer.quantity),
            None,
            None,
            format!(
                "the host applies {offer}; the candidate states no {} it allows",
                offer.quantity
            ),
        );
    }
    // The capabilities the candidate requires.
    if !plug.terms.requires.is_empty() {
        let missing: Vec<&str> = plug
            .terms
            .requires
            .iter()
            .filter(|need| !host.terms.offers.contains(need))
            .map(String::as_str)
            .collect();
        let (verdict, detail) = if host.terms.offers.is_empty() {
            (
                Verdict::Unverified,
                format!(
                    "the candidate requires {}; the host states no capability it offers",
                    plug.terms.requires.join(", ")
                ),
            )
        } else if missing.is_empty() {
            (
                Verdict::Met,
                format!(
                    "the host offers {}, all the candidate requires",
                    plug.terms.requires.join(", ")
                ),
            )
        } else {
            (
                Verdict::Violated,
                format!(
                    "the host does not offer {}; it offers {}",
                    missing.join(", "),
                    host.terms.offers.join(", ")
                ),
            )
        };
        push(
            "capabilities".to_owned(),
            verdict,
            Layer::Message,
            None,
            None,
            detail,
        );
    }
    out
}

/// A candidate standing, in a trial, where `replaces` is plugged in.
pub(super) struct Swap {
    pub(super) replaces: SlotId,
    pub(super) candidate: SlotId,
    pub(super) design: RevisionId,
}

/// One occupant's share of a host's budget: its contact that mates with a host contact carrying
/// the budget's port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub occupant: SlotId,
    pub connector: String,
    /// Its contact on that host contact, when its connector has one.
    pub contact: Option<u32>,
    pub port: Option<String>,
    pub role: Option<Role>,
    pub host_connector: String,
    pub host_contact: u32,
    pub host_role: Role,
    /// What it draws, in the budget's base unit; `None` when that is unknown.
    pub draw: Option<Decimal>,
    /// Why its draw is unknown, when it is.
    pub unknown: Option<String>,
}

/// A host's budget added up over every occupant plugged into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetCheck {
    pub host: SlotId,
    pub budget: Budget,
    /// In the order of the matings, then of the host contacts.
    pub shares: Vec<Share>,
    /// The sum of every draw, when every draw is known.
    pub total: Option<Decimal>,
    /// The base unit of the draws and the total.
    pub unit: String,
    pub verdict: Verdict,
    /// Why, with every draw, the total and the budget's evidence.
    pub detail: String,
}

impl BudgetCheck {
    /// The check as a builder reads it, naming occupants with `name`.
    pub fn describe(&self, name: &dyn Fn(SlotId) -> String) -> String {
        let shares: Vec<String> = self
            .shares
            .iter()
            .map(|share| {
                let contact = share
                    .contact
                    .map_or_else(String::new, |n| format!(" contact {n}"));
                let draw = match (share.draw, &share.unknown) {
                    (Some(draw), _) => format!("draws {draw} {}", self.unit),
                    (None, Some(why)) => why.clone(),
                    (None, None) => "unknown".to_owned(),
                };
                format!(
                    "{} {}{contact} on {} contact {}: {draw}",
                    name(share.occupant),
                    share.connector,
                    share.host_connector,
                    share.host_contact
                )
            })
            .collect();
        format!(
            "{} at {}: {} · {}{}",
            self.budget.describe(),
            name(self.host),
            self.verdict.word(),
            self.detail,
            if shares.is_empty() {
                String::new()
            } else {
                format!(" · {}", shares.join("; "))
            }
        )
    }

    /// The check as a trial condition, its endpoints the host contact and `candidate`'s share
    /// (or the first share, when the candidate draws nothing on it).
    pub(super) fn condition(&self, candidate: SlotId) -> Condition {
        let share = self
            .shares
            .iter()
            .find(|s| s.occurrence_is(candidate))
            .or_else(|| self.shares.first());
        let host = End {
            occurrence: self.host,
            connector: share.map_or_else(String::new, |s| s.host_connector.clone()),
            contact: share.map(|s| s.host_contact),
            port: Some(self.budget.port.clone()),
            role: share.map(|s| s.host_role),
        };
        let candidate = match share.filter(|s| s.occurrence_is(candidate)) {
            Some(s) => End {
                occurrence: candidate,
                connector: s.connector.clone(),
                contact: s.contact,
                port: s.port.clone(),
                role: s.role,
            },
            None => End {
                occurrence: candidate,
                connector: "(none on this port)".to_owned(),
                contact: None,
                port: None,
                role: None,
            },
        };
        Condition {
            what: format!(
                "shared {} budget on {}",
                self.budget.limit.quantity, self.budget.port
            ),
            verdict: self.verdict,
            host,
            candidate,
            detail: self.detail.clone(),
            layer: Some(layer_of(&self.budget.limit.quantity)),
        }
    }
}

impl Share {
    fn occurrence_is(&self, slot: SlotId) -> bool {
        self.occupant == slot
    }
}

/// Every budget placement `host` shares, added up over every occupant plugged into it now.
pub fn shared_budgets(
    doc: &Document,
    set: &Connectors,
    host: SlotId,
) -> Result<Vec<BudgetCheck>, Error> {
    if !doc.placements.contains_key(&host) {
        return Err(Error::Refused(format!(
            "placement {host} is not in the design"
        )));
    }
    Ok(budgets_with(doc, set, host, None))
}

/// What `contact` (an occupant's, on `connector`) draws of `budget`, in `unit`, or why that is
/// unknown.
fn draw_of(
    connector: Option<&Connector>,
    contact: Option<&Contact>,
    host_contact: u32,
    budget: &Budget,
    unit: &str,
) -> (Option<Decimal>, Option<String>) {
    let quantity = &budget.limit.quantity;
    let Some(connector) = connector else {
        return (
            None,
            Some("its connector is not defined: its draw is unknown, not zero".to_owned()),
        );
    };
    let Some(contact) = contact else {
        return (
            None,
            Some(format!(
                "{} has no contact {host_contact}: its draw is unknown, not zero",
                connector.name
            )),
        );
    };
    if contact.role == Role::Unused {
        return (
            Some(Decimal {
                mantissa: 0,
                scale: 0,
            }),
            None,
        );
    }
    let Some(limit) = contact.limits.iter().find(|l| l.quantity == *quantity) else {
        return (
            None,
            Some(format!(
                "its {quantity} on contact {} is not rated: the total is unknown, not zero",
                contact.number
            )),
        );
    };
    match based(limit) {
        Some(stated) if stated.unit == unit => (Some(stated.highest()), None),
        _ => (
            None,
            Some(format!(
                "it states {limit}, which is not compared with {unit}"
            )),
        ),
    }
}

/// Every budget `host` shares, added up over its occupants; with `swap`, the candidate stands in
/// the replaced occupant's place and nowhere else.
pub(super) fn budgets_with(
    doc: &Document,
    set: &Connectors,
    host: SlotId,
    swap: Option<&Swap>,
) -> Vec<BudgetCheck> {
    let Some(design) = doc.placements.get(&host).map(|p| p.definition) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for budget in set.budgets_of(design) {
        let (capacity, unit) = match in_base(budget.limit.value.0, &budget.limit.unit) {
            Some((capacity, unit)) => (Some(capacity), unit.to_owned()),
            None => (None, budget.limit.unit.clone()),
        };
        let mut shares = Vec::new();
        for mating in set.matings.iter().filter(|m| m.host == host) {
            if swap.is_some_and(|s| mating.occurrence == s.candidate) {
                continue;
            }
            let Some(host_connector) = set.connector(design, &mating.host_connector) else {
                continue;
            };
            let (occupant, plug) = match swap {
                Some(s) if mating.occurrence == s.replaces => {
                    (s.candidate, chosen(&set.of(s.design), &mating.connector))
                }
                _ => (
                    mating.occurrence,
                    doc.placements
                        .get(&mating.occurrence)
                        .and_then(|p| set.connector(p.definition, &mating.connector)),
                ),
            };
            for hc in host_connector
                .contacts
                .iter()
                .filter(|c| c.port == budget.port)
            {
                let paired = plug.and_then(|p| p.contact(hc.number));
                let (draw, unknown) = draw_of(plug, paired, hc.number, budget, &unit);
                shares.push(Share {
                    occupant,
                    connector: plug.map_or_else(|| mating.connector.clone(), |p| p.name.clone()),
                    contact: paired.map(|c| c.number),
                    port: paired.map(|c| c.port.clone()),
                    role: paired.map(|c| c.role),
                    host_connector: host_connector.name.clone(),
                    host_contact: hc.number,
                    host_role: hc.role,
                    draw,
                    unknown,
                });
            }
        }
        let total = shares.iter().try_fold(
            Decimal {
                mantissa: 0,
                scale: 0,
            },
            |sum, share| plus(sum, share.draw?),
        );
        let parts: Vec<String> = shares
            .iter()
            .map(|s| {
                s.draw
                    .map_or_else(|| "unknown".to_owned(), |d| format!("{d} {unit}"))
            })
            .collect();
        let summed = if parts.is_empty() {
            "nothing draws on it".to_owned()
        } else {
            parts.join(" + ")
        };
        // `0.80 A + 0.90 A = 1.70 A`, or `nothing draws on it: 0 A`.
        let equals = if parts.is_empty() { ":" } else { " =" };
        let (verdict, detail) = match (total, capacity) {
            (Some(total), Some(capacity)) => {
                if compare(total, capacity) == Ordering::Greater {
                    let more = minus(total, capacity)
                        .map_or_else(|| "?".to_owned(), |d| d.to_string());
                    (
                        Verdict::Violated,
                        format!(
                            "{summed}{equals} {total} {unit}, {more} {unit} more than the shared \
                             {}",
                            budget.limit
                        ),
                    )
                } else {
                    (
                        Verdict::Met,
                        format!("{summed}{equals} {total} {unit} of the shared {}", budget.limit),
                    )
                }
            }
            _ => {
                let why: Vec<&str> = shares
                    .iter()
                    .filter_map(|s| s.unknown.as_deref())
                    .collect();
                (
                    Verdict::Unverified,
                    format!(
                        "{summed}: the total is unknown, not zero ({}) against the shared {}",
                        if why.is_empty() {
                            "a draw cannot be held exactly".to_owned()
                        } else {
                            why.join("; ")
                        },
                        budget.limit
                    ),
                )
            }
        };
        out.push(BudgetCheck {
            host,
            budget: budget.clone(),
            shares,
            total,
            unit,
            verdict,
            detail,
        });
    }
    out
}
