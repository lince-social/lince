//! A through cable on the prototype. The keyed adapter determines which
//! numbered contact exits on the far face. The bench alone tells us whether
//! the conductor actually arrived there.
use super::{Castle, Session, record, write};
use crate::driver::ailuros_project::{apply_edit, bench::wires, circuit};
use lince_ailuros_project::{
    bench::{Contacts, LayoutDoc},
    cables::{self, Authored, Route, Through},
    connectors::{self, Connector, Connectors},
    objects::ObjectKey,
    session::Edit,
};
use lince_ecad::kicad::{circuit::ProjectSheet, sheet::PinId};
use lince_scene::ids::SlotId;
use std::collections::BTreeMap;

struct Adapter<'a> {
    entry: &'a Connector,
    exit: &'a Connector,
}

fn adapter<'a>(
    session: &Session,
    set: &'a Connectors,
    slot: SlotId,
    source: &Authored,
) -> Result<Adapter<'a>, String> {
    let design = session
        .scene()
        .placements
        .get(&slot)
        .ok_or("The adapter placement is missing")?
        .definition;
    let spec = set
        .adapter_of(design)
        .ok_or("Choose a placed adapter with two keyed faces")?;
    let face = |name: &str| {
        set.connector(design, name)
            .filter(|c| c.keyed)
            .ok_or_else(|| format!("The adapter needs a keyed {name} face"))
    };
    if source.cable.face != spec.host_side {
        return Err(format!(
            "Mate the cable to {}. Its key does not enter {}.",
            spec.host_side, source.cable.face
        ));
    }
    Ok(Adapter {
        entry: face(&spec.host_side)?,
        exit: face(&spec.candidate_side)?,
    })
}

impl Adapter<'_> {
    fn through(&self, cavity: &str, number: &str) -> Result<(String, u32), String> {
        let n = cavity
            .parse::<u32>()
            .map_err(|_| format!("Give {cavity} a numbered cavity"))?;
        let contact = self
            .entry
            .contact(n)
            .filter(|_| n.to_string() == cavity)
            .ok_or_else(|| format!("{} has no cavity {cavity}", self.entry.name))?;
        let mut exits = self.exit.contacts.iter().filter(|c| c.port == contact.port);
        let exit = exits
            .next()
            .ok_or_else(|| format!("{} does not carry {}", self.exit.name, contact.port))?;
        if exits.next().is_some() || exit.number.to_string() != number {
            return Err(format!(
                "{} cavity {cavity} carries {} to {} contact {}, not {number}",
                self.entry.name, contact.port, self.exit.name, exit.number
            ));
        }
        Ok((contact.port.clone(), exit.number))
    }
}

fn socket<'a>(
    sheet: &ProjectSheet,
    contacts: &'a Contacts,
    pin: &PinId,
) -> Result<&'a str, String> {
    let label = sheet
        .label(pin)
        .ok_or_else(|| format!("Missing symbol {} on {}", pin.symbol, pin.path))?;
    if sheet.terminal(&label)? != pin {
        return Err(format!("Review the changed terminal {label}"));
    }
    let reference = sheet
        .reference(pin)
        .ok_or("The adapter needs a component pin")?;
    contacts
        .socket_of(&reference, &pin.number)
        .ok_or_else(|| format!("Seat the lead of {label} first"))
}

fn pin([path, symbol, number]: [String; 3]) -> PinId {
    PinId {
        path,
        symbol,
        number,
    }
}
fn store_pin(id: &PinId) -> [String; 3] {
    [id.path.clone(), id.symbol.clone(), id.number.clone()]
}

fn connected(sheet: &ProjectSheet, a: &PinId, b: &PinId) -> bool {
    let graph = sheet.graph();
    a != b
        && graph
            .group_of(a)
            .is_some_and(|g| Some(g) == graph.group_of(b))
}

/// One guarded edit declares and attaches every wire and keeps the exact
/// association. A refusal on the last cavity publishes none of the earlier ones.
pub(crate) fn plan(session: &Session, id: &str, slot: SlotId) -> Result<Edit, String> {
    let mut cables = record(session)?;
    if cables.routes.contains_key(id) {
        return Err(format!("{id} is already routed"));
    }
    let source = cables
        .cables
        .get(id)
        .ok_or_else(|| format!("Author cable {id} first"))?;
    let set =
        Connectors::read_or_empty(session.bytes_of(connectors::PATH)).map_err(|e| e.to_string())?;
    let through = adapter(session, &set, slot, source)?;
    let sheet = circuit::sheet(session)?;
    let (mut layout, mut contacts) =
        circuit::bench(session)?.ok_or("Seat the cable ends on a prototype first")?;
    let mut route = Route {
        slot: slot.to_string(),
        design: through.entry.design.to_string(),
        conductors: BTreeMap::new(),
    };
    let mut changes = vec![];
    for (cavity, leg) in &source.cable.cavities {
        if leg.splice.is_some() {
            return Err(format!("Route each leg of splice {cavity} separately"));
        }
        let (a, b) = (sheet.terminal(&leg.from)?, sheet.terminal(&leg.to)?);
        let (signal, exit) = through.through(cavity, &b.number)?;
        if !connected(&sheet, a, b) {
            return Err(format!(
                "{} and {} do not share a sheet net",
                leg.from, leg.to
            ));
        }
        let free =
            |id: &PinId| wires::nearest_free(&layout, &contacts, socket(&sheet, &contacts, id)?);
        let (start, end) = (free(a)?, free(b)?);
        let (jumper, wire) = wires::append_wire(&mut layout, &mut contacts, &start, &[], &end)?;
        changes.push(wire.edit);
        route.conductors.insert(
            cavity.clone(),
            Through {
                jumper,
                signal,
                exit,
                terminals: [store_pin(a), store_pin(b)],
            },
        );
    }
    cables.routes.insert(id.to_owned(), route);
    changes.push(Edit::Source {
        path: cables::PATH.into(),
        bytes: cables.write().map_err(|e| e.to_string())?,
    });
    Ok(Edit::Batch(changes))
}

struct Physical<'a> {
    circuit: &'a circuit::Circuit,
    layout: &'a LayoutDoc,
    contacts: &'a Contacts,
}
impl Physical<'_> {
    fn check(&self, adapter: &Adapter<'_>, cavity: &str, leg: &Through) -> Result<String, String> {
        let sheet = &self.circuit.sheet;
        let [a, b] = leg.terminals.clone().map(pin);
        let (signal, exit) = adapter.through(cavity, &b.number)?;
        if signal != leg.signal || exit != leg.exit || !connected(sheet, &a, &b) {
            return Err("Review the changed adapter or intended connection".into());
        }
        let jumper = self
            .layout
            .jumpers
            .get(&leg.jumper)
            .ok_or("The jumper is missing")?;
        let actual = self
            .contacts
            .ends_of(&jumper.part)
            .map_err(|e| e.to_string())?;
        let expected = [
            socket(sheet, self.contacts, &a)?,
            socket(sheet, self.contacts, &b)?,
        ];
        // Include permanent solder bridges, but never let the jumper
        // being checked establish its own agreement.
        let groups = self.layout.conductors(None);
        let matches = actual.iter().zip(expected).all(|(hole, want)| {
            groups.get(hole.as_str()).zip(groups.get(want)).is_some_and(|(p, q)| p == q)
        }) && !self
            .circuit
            .divergences
            .iter()
            .any(|d| d.pin == a || d.pin == b);
        let [h1, h2] = actual;
        let [e1, e2] = expected;
        Ok(format!(
            "{} {signal} → {}.{exit} · {} {h1}–{h2} · leads {e1}–{e2} · {}",
            adapter.entry.name,
            adapter.exit.name,
            jumper.part,
            if matches { "agrees" } else { "differs" }
        ))
    }
}

pub(crate) fn comparison(session: &Session) -> Result<String, String> {
    let cables = record(session)?;
    if cables.routes.is_empty() {
        return Ok("No cable routed through an adapter".into());
    }
    let set =
        Connectors::read_or_empty(session.bytes_of(connectors::PATH)).map_err(|e| e.to_string())?;
    let (layout, contacts) = circuit::bench(session)?.ok_or("The prototype is missing")?;
    let circuit = circuit::bind(session)?;
    let bench = Physical {
        layout: &layout,
        contacts: &contacts,
        circuit: &circuit,
    };
    let mut lines = vec![];
    for (id, route) in &cables.routes {
        let held = session
            .scene()
            .placements
            .keys()
            .find(|slot| slot.to_string() == route.slot);
        let through = held
            .ok_or_else(|| "Adapter placement missing".to_owned())
            .and_then(|slot| adapter(session, &set, *slot, &cables.cables[id]))
            .and_then(|a| {
                if a.entry.design.to_string() == route.design {
                    Ok(a)
                } else {
                    Err("Adapter design changed".into())
                }
            });
        for (cavity, leg) in &route.conductors {
            let verdict = through
                .as_ref()
                .map_err(|e| e.to_owned())
                .and_then(|a| bench.check(a, cavity, leg))
                .unwrap_or_else(|why| format!("unresolved · {why}"));
            lines.push(format!("{id} cavity {cavity} · {verdict}"));
        }
    }
    Ok(lines.join("\n"))
}

use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, id: NodeIdx) {
    crate::driver::ailuros_project::caption(
        w,
        body,
        "Select a keyed adapter placement. Use its host face and numbered cavities from seated REF.PIN leads to the numbered exit pins. Releasing a route keeps the wires on the board.",
    );
    let row = look::wrap_row(w, body);
    let v = view.clone();
    look::button(w, row, "Route through keyed adapter", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let Some(ObjectKey::Placement(slot)) = shared.selected().map(|o| o.key) else {
            return v.say(w, "Select the adapter placement first.");
        };
        let typed = look::field_text(w, id);
        let proposed = plan(&shared.session.borrow(), typed.trim(), slot);
        match proposed {
            Ok(edit) => {
                apply_edit(w, &v, &shared, "Route through keyed adapter", edit);
            }
            Err(e) => v.say(w, e),
        }
    });
    let v = view.clone();
    look::button(w, row, "Release cable route", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let typed = look::field_text(w, id);
        let current = record(&shared.session.borrow());
        let result = current.and_then(|mut cables| {
            cables
                .routes
                .remove(typed.trim())
                .ok_or("That cable has no adapter route")?;
            write(&shared, &cables, "Release cable route")
        });
        match result {
            Ok(()) => {
                shared.changed(w);
                v.say(
                    w,
                    "Released the route. The prototype still holds its wires.",
                );
            }
            Err(e) => v.say(w, e),
        }
    });
    let v = view.clone();
    super::value(w, body, "Adapter continuity", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(comparison(&shared.session.borrow()).unwrap_or_else(|why| why))
    });
}
