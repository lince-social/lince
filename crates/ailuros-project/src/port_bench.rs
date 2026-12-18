//! The project's occurrences on a `lince_kernel::ports` bench, and every mated connector checked
//! contact by contact (02, "Describe the boundary of a module").
//!
//! **One device per keyed occurrence.** Each placement of a device definition that carries a local
//! placement key becomes a bench device named by that key, with the kernel interface
//! [`crate::endpoints::devices`] translates from the scene's typed ports: a directed signal stays a
//! signal, a physical terminal stays a terminal of its domain with no direction, a stream stays a
//! stream. The kernel's own checks (direction, kind, domain, unit conversion, one writer, a
//! zero-delay loop) then answer for project occurrences exactly as they answer for fixture B42.
//! A device placement with no key is listed in [`ProjectBench::unkeyed`]: it has no identity a
//! connection could keep, so it is named, never numbered by position.
//!
//! **A connector is a group; a check is per contact.** Each mating of `assembly/connectors.json`
//! ([`crate::connectors::Mating`]) is expanded to its individual contacts by number: contact `n`
//! of the occurrence's connector against contact `n` of the host's. Each pair is checked between
//! the two ports its contacts carry, in contact order, and an allowed pair is accepted on the bench
//! before the next is checked, so a second writer to one input, or a loop the mating closes, is
//! refused at the contact that causes it. A contact with no partner, a port the device does not
//! declare, or an occurrence with no typed interface or no key is reported for that contact and
//! accepts nothing. No contact is matched by name, position or guess.

use std::collections::BTreeMap;

use lince_kernel::ports::{Bench, End};
use lince_scene::doc::{DefinitionKind, Document};
use lince_scene::ids::SlotId;

use crate::Error;
use crate::connectors::{Connector, Connectors, Contact, Mating};
use crate::endpoints;
use crate::session::Session;

/// A device placement the bench cannot hold, because it has no placement key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unkeyed {
    pub slot: SlotId,
    /// Its definition's name.
    pub definition: String,
}

/// What the kernel says about one contact pair.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    /// Allowed and accepted on the bench: what it joins and its sign convention.
    Joins { summary: String, convention: String },
    /// Refused by the kernel: why, and the endpoints at fault by name.
    Refused { why: String, endpoints: Vec<String> },
    /// Not checked: why (no partner contact, no key, no typed interface).
    Unchecked(String),
}

/// One contact number of a mating, with each side's port as the bench names it
/// (`head-test.V5`), `None` for a side with no contact of that number.
#[derive(Clone, Debug, PartialEq)]
pub struct ContactPair {
    pub number: u32,
    pub occurrence: Option<String>,
    pub host: Option<String>,
    pub check: Check,
}

/// One mating, expanded to its contacts.
#[derive(Clone, Debug, PartialEq)]
pub struct MatedContacts {
    pub mating: Mating,
    pub contacts: Vec<ContactPair>,
}

impl MatedContacts {
    /// Whether every contact pair joins.
    pub fn joins(&self) -> bool {
        self.contacts
            .iter()
            .all(|pair| matches!(pair.check, Check::Joins { .. }))
    }
}

/// The project's keyed occurrences on one kernel bench, with every mating's contacts accepted
/// where the kernel allows them.
#[derive(Clone, Debug)]
pub struct ProjectBench {
    /// The bench: one device per keyed occurrence, and each allowed mated contact connected.
    pub bench: Bench,
    /// Each bench device's placement, by key.
    pub devices: BTreeMap<String, SlotId>,
    /// Device placements left off the bench for want of a key.
    pub unkeyed: Vec<Unkeyed>,
    /// Every mating, contact by contact, in the order the connectors file keeps them.
    pub matings: Vec<MatedContacts>,
}

/// The bench `doc` and `set` state. Refused, naming the device, when the kernel refuses a
/// device's interface.
pub fn build(doc: &Document, set: &Connectors) -> Result<ProjectBench, Error> {
    let mut bench = Bench::new();
    let mut devices = BTreeMap::new();
    for device in endpoints::devices(doc)? {
        bench
            .add(&device.key, device.interface.clone())
            .map_err(|why| Error::Refused(format!("device {}: {why}", device.key)))?;
        devices.insert(device.key.clone(), device.slot);
    }
    let unkeyed = doc
        .placements
        .iter()
        .filter(|(_, placement)| placement.key.is_none())
        .filter_map(|(slot, placement)| {
            let definition = doc.definitions.get(&placement.definition)?;
            matches!(definition.kind, DefinitionKind::Device { .. }).then(|| Unkeyed {
                slot: *slot,
                definition: definition.name.to_string(),
            })
        })
        .collect();
    let mut matings = Vec::with_capacity(set.matings.len());
    for mating in &set.matings {
        let contacts = expand(doc, set, &mut bench, mating);
        matings.push(MatedContacts {
            mating: mating.clone(),
            contacts,
        });
    }
    Ok(ProjectBench {
        bench,
        devices,
        unkeyed,
        matings,
    })
}

/// One side of a mating: its bench key, else why its contacts cannot be checked, and its
/// connector, else why there is none.
struct Side<'a> {
    key: Result<String, String>,
    connector: Option<&'a Connector>,
}

fn side<'a>(doc: &Document, set: &'a Connectors, slot: SlotId, connector: &str) -> Side<'a> {
    let Some(placement) = doc.placements.get(&slot) else {
        return Side {
            key: Err(format!("placement {slot} is not in the design")),
            connector: None,
        };
    };
    let name = doc
        .definitions
        .get(&placement.definition)
        .map_or_else(|| slot.to_string(), |d| d.name.to_string());
    let key = match (
        placement.key.as_deref(),
        doc.definitions.get(&placement.definition).map(|d| &d.kind),
    ) {
        (Some(key), Some(DefinitionKind::Device { .. })) => Ok(key.to_owned()),
        (None, _) => Err(format!(
            "{name} has no placement key, so its ports are not on the bench; name it"
        )),
        (Some(key), _) => Err(format!("{key} ({name}) declares no typed ports")),
    };
    Side {
        key,
        connector: set.connector(placement.definition, connector),
    }
}

/// `mating` expanded to its contacts, each checked on `bench` and accepted when allowed.
fn expand(
    doc: &Document,
    set: &Connectors,
    bench: &mut Bench,
    mating: &Mating,
) -> Vec<ContactPair> {
    let ours = side(doc, set, mating.occurrence, &mating.connector);
    let host = side(doc, set, mating.host, &mating.host_connector);
    let numbers: std::collections::BTreeSet<u32> = [ours.connector, host.connector]
        .into_iter()
        .flatten()
        .flat_map(|c| c.contacts.iter().map(|contact| contact.number))
        .collect();
    let named = |side: &Side<'_>, contact: Option<&Contact>| -> Option<String> {
        let contact = contact?;
        Some(match &side.key {
            Ok(key) => format!("{key}.{}", contact.port),
            Err(_) => contact.port.clone(),
        })
    };
    let mut out = Vec::with_capacity(numbers.len());
    for number in numbers {
        let a = ours.connector.and_then(|c| c.contact(number));
        let b = host.connector.and_then(|c| c.contact(number));
        let check = match (a, b, &ours.key, &host.key) {
            (None, _, _, _) => Check::Unchecked(format!(
                "{} has no contact {number}",
                mating.connector
            )),
            (_, None, _, _) => Check::Unchecked(format!(
                "{} has no contact {number}",
                mating.host_connector
            )),
            (_, _, Err(why), _) | (_, _, _, Err(why)) => Check::Unchecked(why.clone()),
            (Some(a), Some(b), Ok(ka), Ok(kb)) => check(
                bench,
                (ka.as_str(), a.port.as_str()),
                (kb.as_str(), b.port.as_str()),
            ),
        };
        out.push(ContactPair {
            number,
            occurrence: named(&ours, a),
            host: named(&host, b),
            check,
        });
    }
    out
}

/// The kernel's answer for one contact pair; an allowed pair is accepted on `bench`.
fn check(bench: &mut Bench, a: (&str, &str), b: (&str, &str)) -> Check {
    let refused = |why: lince_kernel::ports::Refused| Check::Refused {
        why: why.to_string(),
        endpoints: why.endpoints(),
    };
    let ends: Result<(End, End), _> = bench
        .end(a.0, a.1)
        .and_then(|ea| bench.end(b.0, b.1).map(|eb| (ea, eb)));
    let (ea, eb) = match ends {
        Ok(ends) => ends,
        Err(why) => return refused(why),
    };
    let proposal = match bench.check(ea, eb, 0) {
        Ok(proposal) => proposal,
        Err(why) => return refused(why),
    };
    match bench.accept(&proposal) {
        Ok(_) => Check::Joins {
            summary: proposal.summary,
            convention: proposal.convention,
        },
        Err(why) => refused(why),
    }
}

impl Session {
    /// This working branch's keyed occurrences on one kernel bench, with every mated connector
    /// expanded to its contacts and checked ([`build`]).
    pub fn port_bench(&self) -> Result<ProjectBench, Error> {
        let set = Connectors::read_or_empty(self.bytes_of(crate::connectors::PATH))?;
        build(self.scene(), &set)
    }
}
