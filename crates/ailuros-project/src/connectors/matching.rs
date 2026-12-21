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

use super::{
    Adapter, Budget, Condition, Connector, Connectors, Contact, End, Evidence, Exact, Limit, Lost,
    Range, Role, Terms, Verdict, chosen,
};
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

/// The quantities only a powered-down swap judges: what a candidate drives from its own source,
/// what a host contact tolerates while its side is off, and what it withstands.
pub const SWAP_QUANTITIES: [&str; 3] = ["source", "unpowered", "isolation"];

fn stated<'a>(c: &'a Contact, quantity: &str) -> Option<&'a Limit> {
    c.limits.iter().find(|l| l.quantity == quantity)
}

impl Limit {
    /// A complete signed range and the stated value, exactly in volts.
    /// A value outside its own range cannot stand in for a rating.
    pub fn volts(&self) -> Option<(Decimal, Range)> {
        let v = based(self)?;
        let range = Range {
            min: Exact(v.min?),
            max: Exact(v.max?),
        };
        (v.unit == "V" && range.holds(v.value)).then_some((v.value, range))
    }
}

/// Compare the complete signed source window, including negative drive
/// while the host is off. Unknown ranges and failed conversions are never
/// evidence of compatibility, even if the two unit strings happen to match.
fn drive_window(source: &Limit, allowed: &Limit) -> (Verdict, &'static str) {
    let (Some((_, drive)), Some((_, rating))) = (source.volts(), allowed.volts()) else {
        return (
            Verdict::Unverified,
            "need exact voltage ranges on both sides",
        );
    };
    if compare(drive.min.0, rating.min.0) == Ordering::Less {
        (Verdict::Violated, "below the permitted lower voltage")
    } else if compare(drive.max.0, rating.max.0) == Ordering::Greater {
        (Verdict::Violated, "above the permitted upper voltage")
    } else {
        (Verdict::Met, "the entire source range is permitted")
    }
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
            format!(
                "the host states {offer} and the candidate {need}; they cannot be held exactly"
            ),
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
        let layer = if carries_messages(h.role)
            && (carries_messages(c.role) || c.role == Role::Unused)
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
    // What a powered-down swap must also rule out (12, "Check each proposed powered-down swap
    // against polarity, shared reference, voltage ranges, current budgets, isolation and startup
    // order. Identify backfeeding through a signal pin and competing sources"). A candidate that
    // drives a contact from its own source states `source` there; a host states `unpowered`, the
    // most a contact tolerates while its own side is off, and `isolation`, the most it withstands.
    let mut own_source = false;
    for (h, c) in &pairs {
        let Some(drives) = stated(c, "source") else {
            continue;
        };
        own_source = true;
        let at = (Some(h.number), Some(c.number));
        if (h.role == Role::Supply && c.role == Role::Supply) || stated(h, "source").is_some() {
            push(
                format!("competing sources on contact {}", h.number),
                Verdict::Violated,
                physical,
                at.0,
                at.1,
                format!(
                    "the host supplies {} and the candidate drives it too ({drives}): two sources \
                     on one rail",
                    h.port
                ),
            );
        } else {
            let (verdict, detail) = match stated(h, "unpowered") {
                Some(tolerates) => {
                    let (verdict, reason) = drive_window(drives, tolerates);
                    (
                        verdict,
                        format!(
                            "the candidate drives {} at {drives} while the host may be off, which \
                         tolerates {tolerates}: {reason}",
                            c.port
                        ),
                    )
                }
                None => (
                    Verdict::Unverified,
                    format!(
                        "the candidate drives {} from its own source ({drives}) but the host states \
                     no unpowered limit there",
                        c.port
                    ),
                ),
            };
            push(
                format!("backfeed on contact {}", h.number),
                verdict,
                physical,
                at.0,
                at.1,
                detail,
            );
        }
    }
    if own_source {
        // A candidate with its own source shares the host's reference, or every signal floats.
        let shared = pairs
            .iter()
            .find(|(h, c)| h.role == Role::Return && c.role == Role::Return);
        push(
            "shared reference".to_owned(),
            if shared.is_some() {
                Verdict::Met
            } else {
                Verdict::Violated
            },
            physical,
            shared.map(|(h, _)| h.number),
            shared.map(|(_, c)| c.number),
            match shared {
                Some((h, c)) => format!(
                    "host {} and candidate {} share one reference",
                    h.port, c.port
                ),
                None => "the candidate brings its own source and shares no return with the host"
                    .to_owned(),
            },
        );
    }
    for (h, c) in &pairs {
        let Some(withstands) = stated(h, "isolation") else {
            continue;
        };
        let (verdict, detail) = match stated(c, "source") {
            Some(applies) => {
                let (verdict, reason) = drive_window(applies, withstands);
                (
                    verdict,
                    format!(
                        "the host withstands {withstands} and the candidate applies {applies}: {reason}"
                    ),
                )
            }
            None => (
                Verdict::Unverified,
                format!(
                    "the host withstands {withstands} but the candidate states no source it applies there"
                ),
            ),
        };
        push(
            format!("isolation on contact {}", h.number),
            verdict,
            physical,
            Some(h.number),
            Some(c.number),
            detail,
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
        // The swap's own quantities were judged above.
        for need in c.limits.iter().filter(|l| !SWAP_QUANTITIES.contains(&l.quantity.as_str())) {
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
pub(super) struct Swap<'a> {
    pub(super) replaces: SlotId,
    /// Placements whose own matings are left out: the candidate's, and an adapter's.
    pub(super) skip: Vec<SlotId>,
    /// Who the share in the replaced place is counted for: the candidate, or the adapter
    /// carrying it.
    pub(super) occupant: SlotId,
    /// The candidate's design.
    pub(super) design: RevisionId,
    /// What plugs in instead of the candidate's own connector: an adapter's host side carrying it.
    pub(super) plug: Option<&'a Connector>,
}

/// What a host sees of `plug` through `adapter`: the adapter's `host_side`, each contact carrying
/// the candidate contact of the same port. The candidate's current on a supply grows by the
/// adapter's own `current`; the voltage it allows on a supply is raised by the adapter's `drop`
/// (the host must supply that much more); every timing it allows is narrowed by the adapter's
/// `delay`. A limit that cannot be carried exactly is dropped, so it is unknown, never assumed;
/// a contact the candidate does not have carries nothing.
pub(super) fn through(adapter: &Adapter, host_side: &Connector, plug: &Connector) -> Connector {
    let contacts = host_side
        .contacts
        .iter()
        .map(|own| {
            let Some(carried) = plug.contacts.iter().find(|c| c.port == own.port) else {
                return Contact {
                    limits: Vec::new(),
                    protocol: None,
                    ..own.clone()
                };
            };
            let limits = carried
                .limits
                .iter()
                .filter_map(|limit| carry(adapter, carried.role, limit))
                .collect();
            Contact {
                number: own.number,
                port: own.port.clone(),
                role: carried.role,
                order: own.order,
                protocol: carried.protocol.clone(),
                limits,
            }
        })
        .collect();
    Connector {
        design: adapter.design,
        name: host_side.name.clone(),
        gender: host_side.gender,
        keyed: host_side.keyed,
        frame: host_side.frame.clone(),
        contacts,
        mechanics: host_side.mechanics.clone(),
        terms: Terms {
            limits: plug.terms.limits.clone(),
            offers: Vec::new(),
            requires: plug.terms.requires.clone(),
        },
    }
}

/// One candidate limit as the host sees it through `adapter`, or `None` when it cannot be held
/// exactly.
fn carry(adapter: &Adapter, role: Role, limit: &Limit) -> Option<Limit> {
    let low = |b: &Based| b.min.unwrap_or(b.value);
    let negative = |d: Decimal| {
        Some(Decimal {
            mantissa: d.mantissa.checked_neg()?,
            scale: d.scale,
        })
    };
    match (limit.quantity.as_str(), role) {
        ("current", Role::Supply) => match adapter.loss("current") {
            Some(own) => {
                let b = based(own)?;
                moved(limit, own, &b, [b.value, low(&b), b.highest()])
            }
            None => Some(limit.clone()),
        },
        ("voltage", Role::Supply) => match adapter.loss("drop") {
            Some(drop) => {
                let b = based(drop)?;
                moved(limit, drop, &b, [b.value, b.highest(), low(&b)])
            }
            None => Some(limit.clone()),
        },
        ("timing", _) => match &adapter.delay {
            Some(delay) => {
                let b = based(delay)?;
                let add = [negative(b.value)?, negative(low(&b))?, negative(b.highest())?];
                moved(limit, delay, &b, add)
            }
            None => Some(limit.clone()),
        },
        _ => Some(limit.clone()),
    }
}

/// `limit` in its base unit with `add` added to its value, its lower and its upper bound; `None`
/// when `by` is in another base or a sum cannot be held exactly.
fn moved(limit: &Limit, by: &Limit, b: &Based, add: [Decimal; 3]) -> Option<Limit> {
    let l = based(limit)?;
    if l.unit != b.unit {
        return None;
    }
    let (min, max) = (l.min.unwrap_or(l.value), l.max.unwrap_or(l.value));
    Some(Limit {
        quantity: limit.quantity.clone(),
        value: Exact(plus(l.value, add[0])?),
        unit: l.unit.to_owned(),
        range: Some(Range {
            min: Exact(plus(min, add[1])?),
            max: Exact(plus(max, add[2])?),
        }),
        evidence: Evidence {
            source: format!(
                "{} through the adapter's {} ({})",
                limit.evidence.source, by.quantity, by.evidence.source
            ),
            revision: limit.evidence.revision,
        },
    })
}

/// At the adapter's output the socket must carry the plug's own draw.
/// Compare that contact rating here, separately from the input draw plus
/// adapter losses at the host. The protocol and end-to-end budgets are
/// checked once on the carried connection.
pub(super) fn mating_end(connector: &Connector) -> Connector {
    Connector {
        contacts: connector
            .contacts
            .iter()
            .map(|c| Contact {
                limits: c.limits.iter().filter(|l| l.quantity == "current").cloned().collect(),
                protocol: None,
                ..c.clone()
            })
            .collect(),
        terms: Terms::default(),
        ..connector.clone()
    }
}

/// The functions the unmet conditions of a trial take away. `conditions` ends with one condition
/// per check of `budgets`. A condition on a contact that carries messages takes that contact's
/// function from the side that plugs in; any other unmet condition (the mating, a supply, the
/// return, the connector's conditions, a capability) takes all of it. An unmet shared budget
/// takes all of every occupant drawing on it. What the adapter carries is the candidate's.
pub(super) fn lost(
    conditions: &[Condition],
    budgets: &[BudgetCheck],
    through: Option<SlotId>,
    candidate: SlotId,
    offered: &[&Connector],
) -> Vec<Lost> {
    let mut out: Vec<Lost> = Vec::new();
    let mut add = |occurrence: SlotId,
                   connector: &str,
                   port: Option<String>,
                   verdict: Verdict,
                   because: &str| {
        let (occurrence, connector) = if Some(occurrence) == through {
            let own = offered
                .iter()
                .find(|c| {
                    port.as_ref()
                        .is_some_and(|p| c.contacts.iter().any(|k| &k.port == p))
                })
                .or_else(|| offered.first());
            (candidate, own.map_or(connector.to_owned(), |c| c.name.clone()))
        } else {
            (occurrence, connector.to_owned())
        };
        match out
            .iter_mut()
            .find(|l| l.occurrence == occurrence && l.connector == connector && l.port == port)
        {
            Some(found) => {
                // An unknown limit cannot explain a proven loss. Keep every
                // unverified row in the comparison, but cite only conditions
                // with the same verdict as the function they explain.
                if found.verdict != verdict && verdict == Verdict::Violated {
                    found.verdict = verdict;
                    found.because.clear();
                }
                if found.verdict == verdict && !found.because.iter().any(|b| b == because) {
                    found.because.push(because.to_owned());
                }
            }
            None => out.push(Lost {
                occurrence,
                connector,
                port,
                verdict,
                because: vec![because.to_owned()],
            }),
        }
    };
    let judged = conditions.len().saturating_sub(budgets.len());
    for condition in &conditions[..judged] {
        if condition.verdict == Verdict::Met || condition.what == "adapter failure modes" {
            continue;
        }
        let side = &condition.candidate;
        let port = match side.role {
            Some(role) if carries_messages(role) => side.port.clone(),
            _ => None,
        };
        add(
            side.occurrence,
            &side.connector,
            port,
            condition.verdict,
            &condition.what,
        );
    }
    for check in budgets.iter().filter(|c| c.verdict != Verdict::Met) {
        let because = format!(
            "shared {} budget on {}",
            check.budget.limit.quantity, check.budget.port
        );
        for share in &check.shares {
            add(share.occupant, &share.connector, None, check.verdict, &because);
        }
    }
    // A connector lost whole takes its contacts' functions with it: one entry, where it was
    // first found.
    let wholes: Vec<(SlotId, String)> = out
        .iter()
        .filter(|l| l.port.is_none())
        .map(|l| (l.occurrence, l.connector.clone()))
        .collect();
    let mut merged: Vec<Lost> = Vec::new();
    for one in out {
        if !wholes.contains(&(one.occurrence, one.connector.clone())) {
            merged.push(one);
            continue;
        }
        match merged
            .iter_mut()
            .find(|w| w.occurrence == one.occurrence && w.connector == one.connector)
        {
            Some(found) => {
                if one.verdict == Verdict::Violated {
                    found.verdict = Verdict::Violated;
                }
                for because in one.because {
                    if !found.because.contains(&because) {
                        found.because.push(because);
                    }
                }
            }
            None => merged.push(Lost { port: None, ..one }),
        }
    }
    merged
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
    /// In the order of the host's connectors, then of their contacts.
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
            if swap.is_some_and(|s| s.skip.contains(&mating.occurrence)) {
                continue;
            }
            let Some(host_connector) = set.connector(design, &mating.host_connector) else {
                continue;
            };
            let (occupant, plug) = match swap {
                Some(s) if mating.occurrence == s.replaces => (
                    s.occupant,
                    s.plug
                        .or_else(|| chosen(&set.of(s.design), &mating.connector)),
                ),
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
        // In the order of the host's connectors, then contacts: the matings are kept by
        // occurrence identity, which says nothing to a builder.
        shares.sort_by(|a, b| {
            (&a.host_connector, a.host_contact).cmp(&(&b.host_connector, b.host_contact))
        });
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

#[cfg(test)]
mod swap {
    use super::*;
    use crate::connectors::{Frame, Gender, Mechanics, parse_contacts};

    fn side(gender: Gender, contacts: &str) -> Connector {
        let zero = Exact(Decimal {
            mantissa: 0,
            scale: 0,
        });
        Connector {
            design: RevisionId::generate(),
            name: "J1".to_owned(),
            gender,
            keyed: true,
            frame: Frame {
                origin: [zero; 3],
                turn: [zero; 3],
            },
            contacts: parse_contacts(
                contacts,
                &Evidence {
                    source: "synthetic".to_owned(),
                    revision: 1,
                },
            )
            .expect("the contacts read"),
            mechanics: Mechanics::default(),
            terms: Terms::default(),
        }
    }

    fn verdict(conditions: &[Condition], what: &str) -> Option<Verdict> {
        conditions.iter().find(|c| c.what == what).map(|c| c.verdict)
    }

    #[test]
    fn powered_down_checks_include_reverse_drive_and_keep_unreadable_ranges_unknown() {
        let host = side(
            Gender::Socket,
            "1 EN signal-in unpowered=0.3 V range=-0.1..0.3 isolation=0.5 V range=-0.4..0.5; 2 GND return",
        );
        let ids = (SlotId::generate(), SlotId::generate());
        let drive = |rating: &str| {
            side(
                Gender::Plug,
                &format!("1 EN signal-out source={rating}; 2 GND return"),
            )
        };
        let check = |candidate: &Connector, pin, insulation| {
            let result = compare_connectors(ids.0, &host, ids.1, candidate);
            assert_eq!(verdict(&result, "backfeed on contact 1"), Some(pin));
            assert_eq!(verdict(&result, "isolation on contact 1"), Some(insulation));
            assert_eq!(verdict(&result, "shared reference"), Some(Verdict::Met));
        };
        use Verdict::{Met, Unverified, Violated};
        check(&drive("200 mV range=-100..300"), Met, Met);
        check(&drive("200 mV range=-101..300"), Violated, Met);
        check(&drive("200 mV range=-401..300"), Violated, Violated);
        check(&drive("200 mV range=0..501"), Violated, Violated);
        check(&drive("0.2 A range=0..0.2"), Unverified, Unverified);
        let mut incomplete = drive("0.2 V range=0..0.2");
        incomplete.contacts[0].limits[0].range = None;
        check(&incomplete, Unverified, Unverified);
        let other_source = side(
            Gender::Socket,
            "1 EN gpio source=0.2 V range=0..0.2; 2 GND return",
        );
        let result = compare_connectors(ids.0, &other_source, ids.1, &drive("0.2 V range=0..0.2"));
        assert_eq!(
            verdict(&result, "competing sources on contact 1"),
            Some(Violated)
        );
    }

    /// 12 line 15: a self-powered candidate is checked for backfeed through a signal pin, a
    /// competing source on the rail, a shared reference and the host's isolation; a compatible
    /// plug alone establishes none of them.
    #[test]
    fn a_powered_down_swap_finds_backfeed_competing_sources_reference_and_isolation() {
        let host = side(
            Gender::Socket,
            "1 V5 supply current=1 A range=0..1 isolation=12 V range=0..12; 2 GND return; \
             3 EN signal-in unpowered=0.3 V range=0..0.3",
        );
        let at = (SlotId::generate(), SlotId::generate());
        let try_with = |contacts: &str| {
            compare_connectors(at.0, &host, at.1, &side(Gender::Plug, contacts))
        };

        // A plain candidate: no source of its own, so no swap hazard is raised.
        let plain = try_with("1 V5 supply current=0.2 A range=0..0.2; 2 GND return; 3 EN signal-out");
        assert_eq!(verdict(&plain, "shared reference"), None);
        assert_eq!(verdict(&plain, "backfeed on contact 3"), None);
        assert_eq!(
            verdict(&plain, "isolation on contact 1"),
            Some(Verdict::Unverified),
            "the host's isolation is never assumed met"
        );

        // It drives EN at 3.3 V while the host may be off, which tolerates 0.3 V.
        let backfeeds = try_with(
            "1 V5 supply current=0.2 A range=0..0.2; 2 GND return; \
             3 EN signal-out source=3.3 V range=0..3.3",
        );
        assert_eq!(verdict(&backfeeds, "backfeed on contact 3"), Some(Verdict::Violated));
        assert_eq!(verdict(&backfeeds, "shared reference"), Some(Verdict::Met));
        assert_eq!(verdict(&backfeeds, "source on contact 3"), None, "judged once, above");

        // It drives the 5 V rail itself, and at 24 V over the host's 12 V isolation.
        let competes = try_with(
            "1 V5 supply current=0.2 A range=0..0.2 source=24 V range=0..24; 2 GND return; \
             3 EN signal-out",
        );
        assert_eq!(
            verdict(&competes, "competing sources on contact 1"),
            Some(Verdict::Violated)
        );
        assert_eq!(verdict(&competes, "isolation on contact 1"), Some(Verdict::Violated));

        // Its own source and no shared return: every signal floats.
        let floats = try_with(
            "1 V5 supply current=0.2 A range=0..0.2; 2 GND unused; \
             3 EN signal-out source=0.2 V range=0..0.2",
        );
        assert_eq!(verdict(&floats, "shared reference"), Some(Verdict::Violated));
        assert_eq!(verdict(&floats, "backfeed on contact 3"), Some(Verdict::Met));
    }
}
