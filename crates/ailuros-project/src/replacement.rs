//! Replacing one part (02, "Replace one part"): a preview of detaching an occurrence, releasing
//! what it occupies, fitting a candidate and restoring the bindings that still fit, adopted as one
//! guarded edit that keeps the previous configuration available.
//!
//! **What the replaced placement occupies.** Every host connector it is plugged into and its
//! share of each budget those hosts share, every connector of its own another placement is
//! plugged into, the face it is mounted on, and its placement key: the name every other editor
//! binds its ports by (`assembly/bindings.json`). Detaching it releases all of them; fitting the
//! candidate takes them. The candidate's connector of the same name (or its only one) is plugged
//! into each host connector, or into the adapter placement it is fitted through; each placement
//! plugged into the replaced one is plugged into the candidate's connector of the same name; the
//! mount and the key move to the candidate. Where the candidate stands otherwise is its own pose,
//! as 05's mates place it: a replacement changes connections, not geometry.
//!
//! **A binding is restored only where its contact still fits** ([`Fate`]). Each port of the
//! replaced design is followed onto the candidate. The candidate carries it on the same contacts,
//! with the same roles, of the connectors that take the replaced ones' place: kept, and its
//! binding with it. On more contacts than the replaced design did: split. On other contacts or
//! connectors, with another role, or nowhere while its contact now carries another port:
//! reassigned. Nowhere: absent, and its binding is released (its sheet
//! and layout identities are unbound, never moved onto whatever stands there now). A split or
//! reassigned contact is never guessed: it waits for an explicit mapping, `SENSE=OUT` onto a port
//! of the candidate or `SENSE=-` to release it, and the replacement cannot be adopted before.
//!
//! **Five things change together** ([`Preview`]): the assembly (matings, the key, the mount and
//! every shared budget before and after), the wiring (each port's contacts and binding, the
//! candidate's new ports, harness conductors that still end at the replaced placement), the
//! software (firmware installed and devices enrolled there, the part the system describes there
//! and the services that run on or need it, controllers, behavior models), the calibration (the
//! installation's pose calibration and the bound unit's correction curve, which stay with the
//! replaced placement, and each neighbour's, which is kept) and the service steps (power down,
//! unplug in contact order, the removal path, plug in in contact order, install, bind, calibrate,
//! identify and return to service). Every line is worked out from what the project records.
//!
//! **The previous configuration stays available.** The replaced placement stays in the design,
//! plugged into nothing, with its unit, its history and its calibration: a design change moves no
//! real component. The adopted edit keeps a [`Replacement`] in `assembly/connectors.json`, and
//! [`restore`] composes the edit that puts the previous configuration back.

use std::collections::{BTreeMap, BTreeSet};

use lince_scene::doc::{DocOp, Document, Placement};
use lince_scene::ids::SlotId;

use crate::bindings::{self, Association, Binding, Side};
use crate::connectors::{
    self, BudgetCheck, Change, Connector, Connectors, Mapped, Mating, Replacement, Role, Trial,
};
use crate::removals::{self, Removals};
use crate::session::{Edit, Session};
use crate::system::{self, SystemRecord};
use crate::{Error, bench_devices, firmware_records};

/// What becomes of one port of the replaced design on the candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// The candidate carries it on the same contacts, with the same roles.
    Kept,
    /// The candidate carries it on more contacts than the replaced design did.
    Split,
    /// The candidate carries it on other contacts or with another role, or carries it nowhere
    /// while its contact now carries another port.
    Reassigned,
    /// The candidate carries it nowhere.
    Absent,
}

impl Fate {
    /// Its name, in lower case.
    pub fn word(self) -> &'static str {
        match self {
            Fate::Kept => "kept",
            Fate::Split => "split",
            Fate::Reassigned => "reassigned",
            Fate::Absent => "absent",
        }
    }
}

/// One contact: its connector, its number, the port it carries and its role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub connector: String,
    pub number: u32,
    pub port: String,
    pub role: Role,
}

impl Seat {
    fn of(connector: &Connector, contact: &connectors::Contact) -> Seat {
        Seat {
            connector: connector.name.clone(),
            number: contact.number,
            port: contact.port.clone(),
            role: contact.role,
        }
    }

    /// The contact in words: `P1 contact 3 (SENSE, signal-out)`.
    pub fn describe(&self) -> String {
        format!(
            "{} contact {} ({}, {})",
            self.connector,
            self.number,
            self.port,
            self.role.word()
        )
    }
}

/// Where one port's binding lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Restored on this port of the candidate.
    On(String),
    /// Released: its sheet and layout identities are unbound.
    Released,
    /// Split or reassigned, and not mapped yet.
    Unmapped,
}

/// What becomes of one port of the replaced design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortFate {
    pub port: String,
    /// The replaced design's contacts that carry it.
    pub before: Vec<Seat>,
    /// The candidate's contacts that carry it, on any of its connectors.
    pub after: Vec<Seat>,
    /// The candidate's contacts, at the numbers that carried it on the connectors that take the
    /// replaced ones' place, that carry another port now.
    pub displaced: Vec<Seat>,
    pub fate: Fate,
    /// The builder's explicit mapping: onto a port of the candidate (`Some(Some(port))`), or
    /// released (`Some(None)`).
    pub mapped: Option<Option<String>>,
    /// Its binding record under the placement key, as it stands.
    pub bound: Option<Binding>,
}

impl PortFate {
    /// Where its binding lands: an explicit mapping first, then what its fate allows.
    pub fn landing(&self) -> Landing {
        match (&self.mapped, self.fate) {
            (Some(Some(port)), _) => Landing::On(port.clone()),
            (Some(None), _) => Landing::Released,
            (None, Fate::Kept) => Landing::On(self.port.clone()),
            (None, Fate::Absent) => Landing::Released,
            (None, Fate::Split | Fate::Reassigned) => Landing::Unmapped,
        }
    }
}

/// A previewed replacement: what it changes, area by area, and the edit that adopts it.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The trial of the candidate in the replaced placement's place.
    pub trial: Trial,
    /// The placement key that moves to the candidate.
    pub key: Option<String>,
    /// Every port of the replaced design, and every port bound under its key.
    pub ports: Vec<PortFate>,
    /// What adopting it keeps in `assembly/connectors.json`.
    pub record: Replacement,
    pub assembly: Vec<String>,
    pub wiring: Vec<String>,
    pub software: Vec<String>,
    pub calibration: Vec<String>,
    /// Numbered, in the order they are done.
    pub service: Vec<String>,
    /// Why it cannot be adopted as it stands; empty when it can.
    pub blocking: Vec<String>,
    /// The sources adopting it restages.
    pub sources: Vec<String>,
    edit: Edit,
}

impl Preview {
    /// The five areas a replacement changes, each with its lines.
    pub fn areas(&self) -> [(&'static str, &[String]); 5] {
        [
            ("assembly", self.assembly.as_slice()),
            ("wiring", self.wiring.as_slice()),
            ("software", self.software.as_slice()),
            ("calibration", self.calibration.as_slice()),
            ("service steps", self.service.as_slice()),
        ]
    }

    /// The one guarded edit that adopts it, refused while a condition is violated or a split or
    /// reassigned contact waits for its mapping.
    pub fn adopt(&self) -> Result<Edit, Error> {
        if self.blocking.is_empty() {
            Ok(self.edit.clone())
        } else {
            Err(Error::Refused(format!(
                "the replacement cannot be adopted yet: {}",
                self.blocking.join("; ")
            )))
        }
    }
}

/// The explicit mapping as typed: `SENSE=OUT; EN=-`, entries separated by `;` or `,`, `-`
/// releasing a port.
pub fn parse_mapping(text: &str) -> Result<Vec<Mapped>, Error> {
    let mut out: Vec<Mapped> = Vec::new();
    for entry in text.split([';', ',']).map(str::trim).filter(|e| !e.is_empty()) {
        let parsed = entry
            .split_once('=')
            .map(|(from, to)| (from.trim(), to.trim()))
            .filter(|(from, to)| !from.is_empty() && !to.is_empty());
        let Some((from, to)) = parsed else {
            return Err(Error::Refused(format!(
                "{entry:?} maps nothing: type PORT=PORT onto a port of the candidate, or PORT=- \
                 to release it"
            )));
        };
        if out.iter().any(|m| m.from == from) {
            return Err(Error::Refused(format!("{from} is mapped twice")));
        }
        out.push(Mapped {
            from: from.to_owned(),
            to: (to != "-").then(|| to.to_owned()),
        });
    }
    Ok(out)
}

/// Previews fitting placement `candidate` (through placement `through`, an adapter, when given)
/// in place of `replaces`, with the contacts mapped explicitly as `mapping` says, naming
/// placements with `name`. Nothing changes: [`Preview::adopt`] gives the edit.
pub fn preview(
    session: &Session,
    replaces: SlotId,
    candidate: SlotId,
    through: Option<SlotId>,
    mapping: &[Mapped],
    name: &dyn Fn(SlotId) -> String,
) -> Result<Preview, Error> {
    let doc = session.scene();
    let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH))?;
    let trial = match through {
        None => connectors::trial(doc, &set, replaces, candidate)?,
        Some(adapter) => connectors::trial_through(doc, &set, replaces, candidate, adapter)?,
    };
    let head = placement(doc, replaces)?;
    let fitted = placement(doc, candidate)?;
    let replaced_connectors = set.of(head.definition);
    let offered = set.of(fitted.definition);
    let host_matings: Vec<Mating> = set.matings_of(replaces).into_iter().cloned().collect();
    let occupants: Vec<Mating> = set
        .matings
        .iter()
        .filter(|m| m.host == replaces)
        .cloned()
        .collect();
    if through.is_some() && host_matings.len() > 1 {
        return Err(Error::Refused(format!(
            "one adapter carries one connector, and {} is plugged into {} host connectors",
            name(replaces),
            host_matings.len()
        )));
    }
    let key = head.key.as_deref().map(str::to_owned);
    if let (Some(_), Some(own)) = (&key, fitted.key.as_deref()) {
        return Err(Error::Refused(format!(
            "{} is keyed {own} already, and the replacement gives it {}'s key; take its own key \
             away first, so no binding of its own is left behind",
            name(candidate),
            name(replaces)
        )));
    }
    if head.mount.is_some() && fitted.mount.is_some() {
        return Err(Error::Refused(format!(
            "{} is mounted already, and the replacement mounts it where {} is; unmount it first",
            name(candidate),
            name(replaces)
        )));
    }

    // The ports, their contacts and their bindings.
    let all = bindings::of_project(session.sources())?;
    let bound: BTreeMap<String, Binding> = key
        .as_ref()
        .map(|k| {
            all.records()
                .filter(|b| &b.occurrence == k)
                .map(|b| (b.port.clone(), b.clone()))
                .collect()
        })
        .unwrap_or_default();
    let ports = fates(&replaced_connectors, &offered, &bound, mapping)?;
    let label = key.clone().unwrap_or_else(|| name(replaces));
    collisions(&label, &ports)?;

    // The matings it made, the record and the set it leaves.
    let mut made = Vec::new();
    let mut empty_hosts = Vec::new();
    for m in &host_matings {
        let Some(plug) = connectors::chosen(&offered, &m.connector) else {
            empty_hosts.push(m);
            continue;
        };
        match through {
            None => made.push(Mating {
                occurrence: candidate,
                connector: plug.name.clone(),
                host: m.host,
                host_connector: m.host_connector.clone(),
            }),
            Some(adapter) => {
                let stated = set
                    .adapter_of(placement(doc, adapter)?.definition)
                    .ok_or_else(|| {
                        Error::Refused(format!("{}'s design is not an adapter", name(adapter)))
                    })?;
                made.push(Mating {
                    occurrence: adapter,
                    connector: stated.host_side.clone(),
                    host: m.host,
                    host_connector: m.host_connector.clone(),
                });
                made.push(Mating {
                    occurrence: candidate,
                    connector: plug.name.clone(),
                    host: adapter,
                    host_connector: stated.candidate_side.clone(),
                });
            }
        }
    }
    let mut left_out = Vec::new();
    for m in &occupants {
        if set.connector(fitted.definition, &m.host_connector).is_some() {
            made.push(Mating {
                occurrence: m.occurrence,
                connector: m.connector.clone(),
                host: candidate,
                host_connector: m.host_connector.clone(),
            });
        } else {
            left_out.push(m);
        }
    }
    let names: BTreeSet<String> = bound.keys().cloned().collect();
    let (rebinding, renamed, released) = binding_changes(key.as_deref(), &ports, &names);
    let record = Replacement {
        replaced: replaces,
        candidate,
        through,
        previous: host_matings.iter().chain(&occupants).cloned().collect(),
        made,
        key: key.clone(),
        mount: head.mount.is_some(),
        mapping: mapping.to_vec(),
        renamed,
        released,
    };
    let mut after = set.clone();
    after.apply(&Change::Replace(record.clone()), doc)?;

    // The one edit: the key and the mount move, the matings change and the bindings follow.
    let mut ops = Vec::new();
    if head.key.is_some() {
        ops.push(DocOp::Key {
            slot: replaces,
            from: head.key.clone(),
            to: None,
        });
        ops.push(DocOp::Key {
            slot: candidate,
            from: None,
            to: head.key.clone(),
        });
    }
    if let Some(mount) = head.mount {
        ops.push(DocOp::Mount {
            slot: replaces,
            from: Some(mount),
            to: None,
        });
        ops.push(DocOp::Mount {
            slot: candidate,
            from: None,
            to: Some(mount),
        });
    }
    let mut edits = Vec::new();
    if !ops.is_empty() {
        edits.push(Edit::Scene(ops));
    }
    edits.push(Edit::Connector(Change::Replace(record.clone())));
    edits.extend(rebinding.into_iter().map(Edit::Binding));
    let edit = Edit::Batch(edits);
    let sources = session.preview(&edit)?.sources;

    let at = Around {
        session,
        doc,
        set: &set,
        after: &after,
        replaces,
        candidate,
        name,
    };
    let assembly = at.assembly(
        &trial,
        &record,
        &host_matings,
        &occupants,
        &empty_hosts,
        &left_out,
    )?;
    let wiring = at.wiring(&label, &ports, &offered);
    let (software, firmware) = at.software();
    let (calibration, device) = at.calibration(&host_matings, &occupants, through);
    let service = at.service(
        &replaced_connectors,
        &host_matings,
        &occupants,
        &record.made,
        firmware,
        device,
    )?;
    let mut blocking: Vec<String> = trial
        .violated()
        .map(|c| format!("{} is violated ({})", c.what, c.detail))
        .collect();
    blocking.extend(ports.iter().filter(|p| p.landing() == Landing::Unmapped).map(|p| {
        format!(
            "{label}.{} was {} and waits for an explicit mapping: {}=PORT onto a port of the \
             candidate, or {}=- to release it",
            p.port,
            p.fate.word(),
            p.port,
            p.port
        )
    }));
    Ok(Preview {
        trial,
        key,
        ports,
        record,
        assembly,
        wiring,
        software,
        calibration,
        service,
        blocking,
        sources,
        edit,
    })
}

/// The edit that puts back the configuration the replacement that fitted placement `candidate`
/// replaced: its matings, its key, its mount and its bindings, naming placements with `name`.
/// Refused when no kept replacement fitted it, or when what the replacement left has changed
/// since, so a restore undoes exactly what the replacement did.
pub fn restore(
    session: &Session,
    candidate: SlotId,
    name: &dyn Fn(SlotId) -> String,
) -> Result<Edit, Error> {
    let doc = session.scene();
    let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH))?;
    let Some(r) = set.replacement_of(candidate).cloned() else {
        return Err(Error::Refused(format!(
            "no kept replacement fitted {}, so there is no previous configuration to restore",
            name(candidate)
        )));
    };
    let head = placement(doc, r.replaced)?;
    let fitted = placement(doc, candidate)?;
    let mut ops = Vec::new();
    if let Some(key) = &r.key {
        if fitted.key.as_deref() != Some(key.as_str()) {
            return Err(Error::Refused(format!(
                "the key {key} no longer names {}; name it {key} again first",
                name(candidate)
            )));
        }
        if let Some(own) = head.key.as_deref() {
            return Err(Error::Refused(format!(
                "{} is keyed {own} now; take that key away first",
                name(r.replaced)
            )));
        }
        ops.push(DocOp::Key {
            slot: candidate,
            from: fitted.key.clone(),
            to: None,
        });
        ops.push(DocOp::Key {
            slot: r.replaced,
            from: None,
            to: fitted.key.clone(),
        });
    }
    if r.mount {
        let Some(mount) = fitted.mount else {
            return Err(Error::Refused(format!(
                "{} is no longer mounted where the replacement mounted it",
                name(candidate)
            )));
        };
        if head.mount.is_some() {
            return Err(Error::Refused(format!(
                "{} is mounted elsewhere now; unmount it first",
                name(r.replaced)
            )));
        }
        ops.push(DocOp::Mount {
            slot: candidate,
            from: Some(mount),
            to: None,
        });
        ops.push(DocOp::Mount {
            slot: r.replaced,
            from: None,
            to: Some(mount),
        });
    }
    let mut edits = Vec::new();
    if !ops.is_empty() {
        edits.push(Edit::Scene(ops));
    }
    edits.push(Edit::Connector(Change::Restore {
        replaced: r.replaced,
        candidate,
    }));
    if let Some(key) = &r.key {
        let held: BTreeSet<String> = bindings::of_project(session.sources())?
            .records()
            .filter(|b| &b.occurrence == key)
            .map(|b| b.port.clone())
            .collect();
        let back: Vec<(String, String)> = r
            .renamed
            .iter()
            .filter_map(|m| Some((m.to.clone()?, m.from.clone())))
            .collect();
        edits.extend(renames(key, &back, &held).into_iter().map(Edit::Binding));
        for b in &r.released {
            for to in associations(b) {
                edits.push(Edit::Binding(bindings::Change::Bind {
                    occurrence: key.clone(),
                    port: b.port.clone(),
                    to,
                }));
            }
        }
    }
    Ok(Edit::Batch(edits))
}

fn placement(doc: &Document, slot: SlotId) -> Result<&Placement, Error> {
    doc.placements
        .get(&slot)
        .ok_or_else(|| Error::Refused(format!("placement {slot} is not in the design")))
}

/// Every port of the replaced design's connectors and every port bound under its key, followed
/// onto the candidate's connectors.
fn fates(
    replaced: &[&Connector],
    offered: &[&Connector],
    bound: &BTreeMap<String, Binding>,
    mapping: &[Mapped],
) -> Result<Vec<PortFate>, Error> {
    let mut ports: BTreeSet<String> = replaced
        .iter()
        .flat_map(|c| c.contacts.iter().map(|x| x.port.clone()))
        .collect();
    ports.extend(bound.keys().cloned());
    let carried: BTreeSet<&str> = offered
        .iter()
        .flat_map(|c| c.contacts.iter().map(|x| x.port.as_str()))
        .collect();
    for m in mapping {
        if !ports.contains(&m.from) {
            return Err(Error::Refused(format!(
                "the replaced design has no port {} to map",
                m.from
            )));
        }
        if let Some(to) = &m.to
            && !carried.contains(to.as_str())
        {
            return Err(Error::Refused(format!(
                "{} cannot be mapped onto {to}: no contact of the candidate carries {to}",
                m.from
            )));
        }
    }
    let mut out = Vec::new();
    for port in ports {
        let mut before = Vec::new();
        // Where the candidate would carry it if nothing moved: the same numbers and roles, on the
        // connectors that take the replaced ones' place. `None` when one has no such connector.
        let mut expected: Option<Vec<(String, u32, Role)>> = Some(Vec::new());
        let mut displaced: Vec<Seat> = Vec::new();
        for c in replaced {
            let here: Vec<&connectors::Contact> =
                c.contacts.iter().filter(|x| x.port == port).collect();
            if here.is_empty() {
                continue;
            }
            before.extend(here.iter().map(|x| Seat::of(c, x)));
            let Some(counterpart) = connectors::chosen(offered, &c.name) else {
                expected = None;
                continue;
            };
            if let Some(expected) = expected.as_mut() {
                expected.extend(
                    here.iter()
                        .map(|x| (counterpart.name.clone(), x.number, x.role)),
                );
            }
            for x in &counterpart.contacts {
                let seat = Seat::of(counterpart, x);
                if x.port != port
                    && x.role != Role::Unused
                    && here.iter().any(|h| h.number == x.number)
                    && !displaced.contains(&seat)
                {
                    displaced.push(seat);
                }
            }
        }
        // Every contact of the candidate that carries it, on any of its connectors.
        let after: Vec<Seat> = offered
            .iter()
            .flat_map(|c| {
                c.contacts
                    .iter()
                    .filter(|x| x.port == port)
                    .map(|x| Seat::of(c, x))
            })
            .collect();
        let fate = if after.is_empty() {
            if displaced.is_empty() {
                Fate::Absent
            } else {
                Fate::Reassigned
            }
        } else if before.is_empty() {
            // Bound under the key but carried by no contact of the replaced design.
            Fate::Kept
        } else if after.len() > before.len() {
            Fate::Split
        } else {
            let mut found: Vec<(String, u32, Role)> = after
                .iter()
                .map(|s| (s.connector.clone(), s.number, s.role))
                .collect();
            found.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
            let same = expected.is_some_and(|mut expected| {
                expected.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
                expected == found
            });
            if same && displaced.is_empty() {
                Fate::Kept
            } else {
                Fate::Reassigned
            }
        };
        let mapped = mapping
            .iter()
            .find(|m| m.from == port)
            .map(|m| m.to.clone());
        out.push(PortFate {
            bound: bound.get(&port).cloned(),
            port,
            before,
            after,
            displaced,
            fate,
            mapped,
        });
    }
    Ok(out)
}

/// Refuses two bindings that would end under one port name.
fn collisions(label: &str, ports: &[PortFate]) -> Result<(), Error> {
    let mut ends: BTreeMap<String, &str> = BTreeMap::new();
    for p in ports.iter().filter(|p| p.bound.is_some()) {
        let end = match p.landing() {
            Landing::On(port) => port,
            Landing::Released | Landing::Unmapped => p.port.clone(),
        };
        if let Some(other) = ends.insert(end.clone(), p.port.as_str()) {
            return Err(Error::Refused(format!(
                "{label}.{other} and {label}.{} would both be bound as {label}.{end}; map one of \
                 them elsewhere, or release it",
                p.port
            )));
        }
    }
    Ok(())
}

/// The binding changes under `key`: every released record's sheet and layout unbound, every
/// mapped record renamed; and what the record keeps of both.
fn binding_changes(
    key: Option<&str>,
    ports: &[PortFate],
    held: &BTreeSet<String>,
) -> (Vec<bindings::Change>, Vec<Mapped>, Vec<Binding>) {
    let Some(key) = key else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let mut changes = Vec::new();
    let mut moves = Vec::new();
    let mut released = Vec::new();
    for p in ports {
        let Some(b) = &p.bound else {
            continue;
        };
        match p.landing() {
            Landing::On(to) if to != p.port => moves.push((p.port.clone(), to)),
            Landing::Released if b.has_sheet() || b.has_layout() => {
                for (has, what) in [(b.has_sheet(), Side::Sheet), (b.has_layout(), Side::Layout)] {
                    if has {
                        changes.push(bindings::Change::Unbind {
                            occurrence: key.to_owned(),
                            port: p.port.clone(),
                            what,
                        });
                    }
                }
                released.push(b.clone());
            }
            _ => {}
        }
    }
    changes.extend(renames(key, &moves, held));
    let renamed = moves
        .into_iter()
        .map(|(from, to)| Mapped { from, to: Some(to) })
        .collect();
    (changes, renamed, released)
}

/// Renames under `key`, each `(from, to)`, through a name no record holds first, so two ports
/// that trade names do not refuse each other.
fn renames(
    key: &str,
    moves: &[(String, String)],
    held: &BTreeSet<String>,
) -> Vec<bindings::Change> {
    let mut used: BTreeSet<String> = held.clone();
    used.extend(moves.iter().flat_map(|(from, to)| [from.clone(), to.clone()]));
    let mut first = Vec::new();
    let mut then = Vec::new();
    for (from, to) in moves.iter().filter(|(from, to)| from != to) {
        let mut aside = format!("{from}~");
        while used.contains(&aside) {
            aside.push('~');
        }
        used.insert(aside.clone());
        first.push(bindings::Change::Rename {
            occurrence: key.to_owned(),
            from: from.clone(),
            to: aside.clone(),
        });
        then.push(bindings::Change::Rename {
            occurrence: key.to_owned(),
            from: aside,
            to: to.clone(),
        });
    }
    first.extend(then);
    first
}

/// The editor identities a record holds, as they would be bound again.
fn associations(b: &Binding) -> Vec<Association> {
    let mut out = Vec::new();
    let sheet = (&b.sheet_path, &b.symbol_uuid, &b.pin);
    if let (Some(sheet_path), Some(symbol_uuid), Some(pin)) = sheet {
        out.push(Association::Sheet {
            sheet_path: sheet_path.clone(),
            symbol_uuid: symbol_uuid.clone(),
            pin: pin.clone(),
        });
    }
    if let (Some(board), Some(footprint_uuid)) = (&b.board, &b.footprint_uuid)
        && !b.pad_uuids.is_empty()
    {
        out.push(Association::Layout {
            board: board.clone(),
            footprint_uuid: footprint_uuid.clone(),
            pad_uuids: b.pad_uuids.clone(),
        });
    }
    out
}

/// A record's identities in words.
fn identities(b: &Binding) -> String {
    let mut parts = Vec::new();
    let sheet = (&b.sheet_path, &b.symbol_uuid, &b.pin);
    if let (Some(sheet_path), Some(symbol_uuid), Some(pin)) = sheet {
        parts.push(format!("sheet pin {pin} of symbol {symbol_uuid} on {sheet_path}"));
    }
    if let (Some(board), Some(footprint_uuid)) = (&b.board, &b.footprint_uuid)
        && !b.pad_uuids.is_empty()
    {
        parts.push(format!(
            "{} pad(s) of footprint {footprint_uuid} on {board}",
            b.pad_uuids.len()
        ));
    }
    if parts.is_empty() {
        "no sheet pin and no pad".to_owned()
    } else {
        parts.join(" and ")
    }
}

/// When the contacts of a mated pair make (or break): the order `first` states, else the one
/// `second` states.
fn sequence(first: Option<&Connector>, second: Option<&Connector>, making: bool) -> String {
    let stated = |c: Option<&Connector>| {
        let mut out: Vec<(u32, u32)> = c
            .into_iter()
            .flat_map(|c| &c.contacts)
            .filter_map(|x| x.order.map(|order| (order, x.number)))
            .collect();
        out.sort_unstable();
        out
    };
    let mut order = stated(first);
    if order.is_empty() {
        order = stated(second);
    }
    if order.is_empty() {
        return " (contact order not stated)".to_owned();
    }
    if !making {
        order.reverse();
    }
    // Contacts of one order make together; each group after the one before.
    let mut groups: Vec<(u32, Vec<String>)> = Vec::new();
    for (at, number) in order {
        match groups.last_mut() {
            Some((last, numbers)) if *last == at => numbers.push(number.to_string()),
            _ => groups.push((at, vec![number.to_string()])),
        }
    }
    let groups: Vec<String> = groups
        .into_iter()
        .map(|(_, numbers)| numbers.join(" and "))
        .collect();
    format!(
        " (contacts {} {})",
        if making { "make" } else { "break" },
        groups.join(" then ")
    )
}

/// What the lines of each area read.
struct Around<'a> {
    session: &'a Session,
    doc: &'a Document,
    /// The connectors as they stand, and as the replacement leaves them.
    set: &'a Connectors,
    after: &'a Connectors,
    replaces: SlotId,
    candidate: SlotId,
    name: &'a dyn Fn(SlotId) -> String,
}

impl Around<'_> {
    /// The names other records give the replaced placement: its slot, and its key.
    fn names(&self) -> Vec<String> {
        let mut out = vec![self.replaces.to_string()];
        if let Some(key) = self.doc.placements.get(&self.replaces).and_then(|p| p.key.as_deref()) {
            out.push(key.to_owned());
        }
        out
    }

    fn assembly(
        &self,
        trial: &Trial,
        record: &Replacement,
        host_matings: &[Mating],
        occupants: &[Mating],
        empty_hosts: &[&Mating],
        left_out: &[&Mating],
    ) -> Result<Vec<String>, Error> {
        let name = self.name;
        let (head, fitted) = (name(self.replaces), name(self.candidate));
        let mut out = Vec::new();
        for m in host_matings {
            out.push(format!(
                "detach {head} {} from {} {}",
                m.connector,
                name(m.host),
                m.host_connector
            ));
        }
        for m in occupants {
            out.push(format!(
                "unplug {} {} from {head} {}",
                name(m.occurrence),
                m.connector,
                m.host_connector
            ));
        }
        for m in &record.made {
            out.push(format!(
                "plug {} {} into {} {}",
                name(m.occurrence),
                m.connector,
                name(m.host),
                m.host_connector
            ));
        }
        for m in empty_hosts {
            out.push(format!(
                "{} {} stays empty: {fitted} has no connector to take {}'s place",
                name(m.host),
                m.host_connector,
                m.connector
            ));
        }
        for m in left_out {
            out.push(format!(
                "{} {} stays unplugged: {fitted} has no connector {}",
                name(m.occurrence),
                m.connector,
                m.host_connector
            ));
        }
        match &record.key {
            Some(key) => out.push(format!("the placement key {key} moves from {head} to {fitted}")),
            None => out.push(format!("{head} has no placement key, so no key moves")),
        }
        if let Some(mount) = self.doc.placements.get(&self.replaces).and_then(|p| p.mount) {
            out.push(format!(
                "the mount on {} moves from {head} to {fitted}",
                name(mount.support)
            ));
        }
        // Every budget the hosts share, before and after; and those of the replaced placement,
        // which its occupants leave for the candidate's.
        let mut hosts: Vec<SlotId> = Vec::new();
        for m in host_matings {
            if !hosts.contains(&m.host) {
                hosts.push(m.host);
            }
        }
        for host in hosts {
            let before = connectors::shared_budgets(self.doc, self.set, host)?;
            let after = connectors::shared_budgets(self.doc, self.after, host)?;
            for (was, is) in before.iter().zip(&after) {
                out.push(format!(
                    "{} at {}: {} → {}",
                    was.budget.describe(),
                    name(host),
                    budget_state(was),
                    budget_state(is)
                ));
            }
        }
        if !occupants.is_empty() {
            for was in connectors::shared_budgets(self.doc, self.set, self.replaces)? {
                out.push(format!(
                    "{} at {head}: {} → released",
                    was.budget.describe(),
                    budget_state(&was)
                ));
            }
            for is in connectors::shared_budgets(self.doc, self.after, self.candidate)? {
                out.push(format!(
                    "{} at {fitted}: {}",
                    is.budget.describe(),
                    budget_state(&is)
                ));
            }
        }
        let (met, violated, unverified) = trial.counts();
        out.push(format!(
            "the trial: {met} met · {violated} violated · {unverified} unverified"
        ));
        out.extend(trial.lost.iter().map(|l| format!("function {}", l.describe(name))));
        out.push(format!(
            "{head} stays in the design, plugged into nothing, with its unit, its history and its \
             calibration: the previous configuration, kept to restore"
        ));
        Ok(out)
    }

    fn wiring(&self, label: &str, ports: &[PortFate], offered: &[&Connector]) -> Vec<String> {
        let name = self.name;
        let fitted = name(self.candidate);
        let seats = |seats: &[Seat]| {
            if seats.is_empty() {
                "nowhere".to_owned()
            } else {
                seats.iter().map(Seat::describe).collect::<Vec<_>>().join(", ")
            }
        };
        let mut out = Vec::new();
        let mut landed: BTreeSet<String> = BTreeSet::new();
        for p in ports {
            let mapped = match &p.mapped {
                Some(Some(to)) => format!(", mapped onto {to}"),
                Some(None) => ", mapped onto none".to_owned(),
                None => String::new(),
            };
            let mut contacts = format!("{} → {}", seats(&p.before), seats(&p.after));
            if !p.displaced.is_empty() {
                contacts.push_str(&format!(" (now carrying {})", seats(&p.displaced)));
            }
            let landing = p.landing();
            if let Landing::On(to) = &landing {
                landed.insert(to.clone());
            }
            let binding = match (&p.bound, &landing) {
                (None, Landing::Unmapped) => {
                    "bound to nothing; it waits for an explicit mapping".to_owned()
                }
                (None, _) => "bound to nothing".to_owned(),
                (Some(b), Landing::On(to)) if *to == p.port => {
                    format!("its binding to {} is restored", identities(b))
                }
                (Some(b), Landing::On(to)) => format!(
                    "its binding to {} is restored as {label}.{to}",
                    identities(b)
                ),
                (Some(b), Landing::Released) => {
                    format!("its binding to {} is released", identities(b))
                }
                (Some(b), Landing::Unmapped) => format!(
                    "its binding to {} waits for an explicit mapping",
                    identities(b)
                ),
            };
            out.push(format!(
                "{label}.{}: {}{mapped}: {contacts} · {binding}",
                p.port,
                p.fate.word()
            ));
        }
        for c in offered {
            for x in &c.contacts {
                if !landed.contains(&x.port) && !ports.iter().any(|p| p.port == x.port) {
                    out.push(format!(
                        "{label}.{}: new on {fitted} {}: bound to nothing",
                        x.port,
                        Seat::of(c, x).describe()
                    ));
                }
            }
        }
        if self
            .doc
            .placements
            .get(&self.replaces)
            .is_some_and(|p| p.key.is_none())
        {
            out.push(format!(
                "{} has no placement key, so no binding names its ports",
                name(self.replaces)
            ));
        }
        for (slot, p) in &self.doc.placements {
            let Some(harness) = &p.harness else {
                continue;
            };
            for (i, pair) in harness.ends.iter().enumerate() {
                for end in pair {
                    if end.path.first() == Some(&self.replaces) {
                        out.push(format!(
                            "harness {} conductor {} at cavity {} still ends at {}: re-terminate \
                             it on {fitted}",
                            name(*slot),
                            i + 1,
                            end.cavity,
                            name(self.replaces)
                        ));
                    }
                }
            }
        }
        out
    }

    /// The software lines, and whether firmware is installed or a device enrolled there.
    fn software(&self) -> (Vec<String>, bool) {
        let name = self.name;
        let (head, fitted) = (name(self.replaces), name(self.candidate));
        let names = self.names();
        let mut out = Vec::new();
        let mut firmware = false;
        for (path, staged) in self.session.sources() {
            if !path.starts_with("firmware/") {
                continue;
            }
            if path.ends_with(&format!("/{}", firmware_records::INSTALLATION)) {
                match firmware_records::read_installation(path, &staged.bytes) {
                    Ok(i) if names.contains(&i.placement) => {
                        firmware = true;
                        out.push(format!(
                            "{path}: {} installed on {} {} at {head} stays with that unit; \
                             {fitted} needs its own installation",
                            i.artifact_fingerprint, i.chip, i.device_mac
                        ));
                    }
                    Ok(_) => {}
                    Err(e) => out.push(format!(
                        "{path} cannot be read ({e}), so whether it names {head} is unknown"
                    )),
                }
            } else if path.ends_with(&format!("/{}", firmware_records::ENROLLMENT)) {
                match firmware_records::read_enrollment(path, &staged.bytes) {
                    Ok(e) if names.contains(&e.placement) => {
                        firmware = true;
                        out.push(format!(
                            "{path}: device {} enrolled at {head} stays with that unit; enroll \
                             {fitted}'s",
                            e.device_uid
                        ));
                    }
                    Ok(_) => {}
                    Err(e) => out.push(format!(
                        "{path} cannot be read ({e}), so whether it names {head} is unknown"
                    )),
                }
            }
        }
        match SystemRecord::read(self.session.bytes_of(system::PATH)) {
            Ok(record) => {
                for part in record.parts.iter().filter(|p| names.contains(&p.placement)) {
                    out.push(format!(
                        "{head} is described as a {} with drivers {}: that describes the part \
                         leaving; describe {fitted}",
                        part.kind.id(),
                        if part.drivers.is_empty() {
                            "not stated".to_owned()
                        } else {
                            part.drivers.join(", ")
                        }
                    ));
                }
                for s in &record.services {
                    if names.contains(&s.runs_on) {
                        out.push(format!(
                            "service {} runs on {head}: assign it to {fitted} or another module",
                            s.service
                        ));
                    }
                    if s.needs.iter().any(|n| names.contains(n)) {
                        out.push(format!(
                            "service {} needs {head}: it goes without until it is assigned \
                             {fitted}",
                            s.service
                        ));
                    }
                }
            }
            Err(e) => out.push(format!(
                "{} cannot be read ({e}), so which services need {head} is unknown",
                system::PATH
            )),
        }
        let controller = |slot| connectors::is_controller(self.doc, self.set, slot);
        match (controller(self.replaces), controller(self.candidate)) {
            (true, true) => out.push(format!(
                "{fitted} is a controller like {head}: its firmware is its own, built and \
                 installed for it"
            )),
            (true, false) => out.push(format!(
                "{head} is a controller and {fitted} is not: what ran on {head} has nowhere to run"
            )),
            (false, true) => out.push(format!("{fitted} is a controller: it needs its firmware")),
            (false, false) => {}
        }
        let models = |slot: SlotId| self.doc.placements.get(&slot).map_or(0, |p| p.behaviors.len());
        let (was, is) = (models(self.replaces), models(self.candidate));
        if was + is > 0 {
            out.push(format!(
                "{head} selects {was} behavior model(s), which stay with it; {fitted} selects {is}"
            ));
        }
        if out.is_empty() {
            out.push(format!("no firmware, service, controller or model names {head}"));
        }
        (out, firmware)
    }

    /// The calibration lines, and whether a device is bound at the replaced placement.
    fn calibration(
        &self,
        host_matings: &[Mating],
        occupants: &[Mating],
        through: Option<SlotId>,
    ) -> (Vec<String>, bool) {
        let name = self.name;
        let (head, fitted) = (name(self.replaces), name(self.candidate));
        let unit = |slot: SlotId| {
            self.doc
                .placements
                .get(&slot)
                .and_then(|p| p.installed().cloned())
        };
        let mut out = Vec::new();
        match unit(self.replaces) {
            Some(i) => out.push(format!(
                "unit {} at {head} is {}: that belongs to its installation and stays with it",
                i.unit,
                if i.calibration.is_some() {
                    "calibrated"
                } else {
                    "not calibrated"
                }
            )),
            None => out.push(format!("no unit is installed at {head}, so it holds no calibration")),
        }
        match unit(self.candidate) {
            Some(i) => out.push(format!(
                "unit {} at {fitted} is {}",
                i.unit,
                if i.calibration.is_some() {
                    "calibrated"
                } else {
                    "not calibrated"
                }
            )),
            None => out.push(format!(
                "{fitted} has no unit installed and no calibration: calibrate it once fitted"
            )),
        }
        let names = self.names();
        let mut bound = false;
        match self.session.bytes_of(bench_devices::PATH) {
            None => {}
            Some(bytes) => match bench_devices::read(bench_devices::PATH, bytes) {
                Ok(devices) => {
                    for b in devices.bindings.iter().filter(|b| names.contains(&b.placement)) {
                        bound = true;
                        out.push(match &b.correction {
                            Some(c) => format!(
                                "unit {}'s correction curve from {} stays with {head}'s device \
                                 binding; {fitted} needs its own",
                                b.unit, c.sent
                            ),
                            None => format!(
                                "unit {} is bound at {head} and stays bound there; bind \
                                 {fitted}'s",
                                b.unit
                            ),
                        });
                    }
                }
                Err(e) => out.push(format!(
                    "{} cannot be read ({e}), so whether a unit is bound at {head} is unknown",
                    bench_devices::PATH
                )),
            },
        }
        // Every neighbour keeps its ports and its calibration: each host, each occupant, the
        // adapter, and whatever else is plugged into the same hosts.
        let mut neighbours: Vec<SlotId> = Vec::new();
        let hosts: Vec<SlotId> = host_matings.iter().map(|m| m.host).collect();
        let sharing = self
            .set
            .matings
            .iter()
            .filter(|m| hosts.contains(&m.host))
            .map(|m| m.occurrence);
        let around = hosts
            .iter()
            .copied()
            .chain(occupants.iter().map(|m| m.occurrence))
            .chain(through)
            .chain(sharing);
        for slot in around {
            if slot != self.replaces && slot != self.candidate && !neighbours.contains(&slot) {
                neighbours.push(slot);
            }
        }
        for slot in neighbours {
            out.push(match unit(slot) {
                Some(i) => format!(
                    "{} keeps its ports and its calibration: unit {}, {}",
                    name(slot),
                    i.unit,
                    if i.calibration.is_some() {
                        "calibrated"
                    } else {
                        "not calibrated"
                    }
                ),
                None => format!(
                    "{} keeps its ports; no unit is installed there to calibrate",
                    name(slot)
                ),
            });
        }
        (out, bound)
    }

    /// The service steps, numbered; `firmware` and `device` say whether firmware or a bound
    /// device stood at the replaced placement.
    fn service(
        &self,
        replaced: &[&Connector],
        host_matings: &[Mating],
        occupants: &[Mating],
        made: &[Mating],
        firmware: bool,
        device: bool,
    ) -> Result<Vec<String>, Error> {
        let name = self.name;
        let (head, fitted) = (name(self.replaces), name(self.candidate));
        let design = |slot: SlotId| self.doc.placements.get(&slot).map(|p| p.definition);
        let connector = |slot: SlotId, connector: &str| {
            design(slot).and_then(|d| self.set.connector(d, connector))
        };
        let mut steps = Vec::new();
        if replaced
            .iter()
            .any(|c| c.contacts.iter().any(|x| x.role == Role::Supply))
        {
            let mut hosts: Vec<String> = Vec::new();
            for m in host_matings {
                let host = name(m.host);
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
            steps.push(format!(
                "power down {} before touching {head}: it carries a supply",
                hosts.join(", ")
            ));
        }
        for m in occupants {
            steps.push(format!(
                "unplug {} {} from {head} {}{}",
                name(m.occurrence),
                m.connector,
                m.host_connector,
                sequence(
                    connector(m.occurrence, &m.connector),
                    connector(self.replaces, &m.host_connector),
                    false
                )
            ));
        }
        for m in host_matings {
            steps.push(format!(
                "unplug {head} {} from {} {}{}",
                m.connector,
                name(m.host),
                m.host_connector,
                sequence(
                    connector(self.replaces, &m.connector),
                    connector(m.host, &m.host_connector),
                    false
                )
            ));
        }
        let removals = Removals::read_or_empty(self.session.bytes_of(removals::PATH))?;
        for r in removals
            .removals
            .iter()
            .filter(|r| r.placement == self.replaces || r.moving.contains(&self.replaces))
        {
            let path: Vec<String> = r
                .steps
                .iter()
                .map(|s| {
                    format!(
                        "along ({}, {}, {}) {} mm",
                        s.along[0], s.along[1], s.along[2], s.distance_mm
                    )
                })
                .collect();
            steps.push(format!("take it out by removal {}: {}", r.name, path.join(", then ")));
        }
        steps.push(format!(
            "set {head} aside unchanged: it is the previous configuration"
        ));
        for m in made {
            steps.push(format!(
                "plug {} {} into {} {}{}",
                name(m.occurrence),
                m.connector,
                name(m.host),
                m.host_connector,
                sequence(
                    connector(m.occurrence, &m.connector),
                    connector(m.host, &m.host_connector),
                    true
                )
            ));
        }
        if firmware || connectors::is_controller(self.doc, self.set, self.candidate) {
            steps.push(format!("build, install and enroll {fitted}'s firmware"));
        }
        if device {
            steps.push(format!("bind the device that stands in {fitted}"));
        }
        steps.push(format!("calibrate {fitted} where it is fitted"));
        steps.push(format!(
            "identify {fitted}'s unit afresh, then return it to service explicitly"
        ));
        Ok(steps
            .into_iter()
            .enumerate()
            .map(|(i, step)| format!("{}. {step}", i + 1))
            .collect())
    }
}

/// A budget's verdict and its sum.
fn budget_state(check: &BudgetCheck) -> String {
    format!("{} ({})", check.verdict.word(), check.detail)
}
