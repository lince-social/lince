use std::collections::BTreeMap;

use lince_kernel::ports::{Bench, End};
use lince_scene::doc::{DefinitionKind, Document};
use lince_scene::ids::SlotId;

use crate::Error;
use crate::connectors::{Connector, Connectors, Contact, Mating};
use crate::endpoints;
use crate::session::Session;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unkeyed {
    pub slot: SlotId,
    pub definition: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Joins { summary: String, convention: String },
    Refused { why: String, endpoints: Vec<String> },
    Unchecked(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContactPair {
    pub number: u32,
    pub occurrence: Option<String>,
    pub host: Option<String>,
    pub check: Check,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatedContacts {
    pub mating: Mating,
    pub contacts: Vec<ContactPair>,
}

impl MatedContacts {
    pub fn joins(&self) -> bool {
        self.contacts
            .iter()
            .all(|pair| matches!(pair.check, Check::Joins { .. }))
    }
}

#[derive(Clone, Debug)]
pub struct ProjectBench {
    pub bench: Bench,
    pub devices: BTreeMap<String, SlotId>,
    pub unkeyed: Vec<Unkeyed>,
    pub matings: Vec<MatedContacts>,
}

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
    pub fn port_bench(&self) -> Result<ProjectBench, Error> {
        let set = Connectors::read_or_empty(self.bytes_of(crate::connectors::PATH))?;
        build(self.scene(), &set)
    }
}
