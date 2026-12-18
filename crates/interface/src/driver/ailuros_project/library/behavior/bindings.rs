//! What the component being drawn binds, and to what (Behavior, "Bind symbol pins, package
//! contacts, sockets, optional PCB pads and model terminals by stable identities. Display missing
//! or ambiguous bindings. No footprint is required to test a leaded part on a breadboard.").
//!
//! **Every binding is keyed by a stable identity, never by a name or a place.** A symbol pin is
//! its number; a package contact (a measured lead) is its number, and the pin of that number lands
//! on it; a PCB pad is its number, the same way KiCad joins a pin to a pad; a model terminal is the
//! port name the variant's terminal map gives the pin's number; a breadboard socket is the hole
//! the bench's contact table records for a placed occurrence's reference and pin number. Renaming
//! a pin moves none of these.
//!
//! **A leaded part needs no footprint.** `Add lead` measures a lead (its number, where it leaves
//! the body and how thick it is) as the package contact a breadboard socket takes. A component
//! with leads and no pads is accepted as its symbol alone, naming no footprint
//! ([`lince_ecad::kicad::component::LEADS_PROPERTY`]); the bench's libraries offer it, `Insert
//! part` seats it by its leads and the sheet projects it, while every board refuses it by name
//! until a land pattern is drawn. Pads sketched beside the leads are that optional land pattern.
//!
//! **`Bindings` shows every terminal's five bindings and lists each one that is missing or
//! ambiguous** ([`report`]): a pin on no lead or no pad, a lead or pad no pin takes, a model port
//! no pin binds or a pin with no port, a placed lead in no socket; two visible pins of one name,
//! a lead and its pad in different places, two pins on one model port.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::{ComponentDraft, LIBRARY};
use lince_ecad::kicad::nm_to_mm;
use lince_mixed_signal::behavior;

use super::super::super::{Castle, Shared, circuit};
use super::super::{change, field, kicad_files};

/// One placed occurrence of the component on the sheet: its reference and the socket the bench's
/// contact table holds for each of its pin numbers that sits in one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) reference: String,
    pub(crate) sockets: BTreeMap<String, String>,
}

/// The bindings of a component, as `Bindings` shows them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    /// One line per terminal: its pins, leads, pads, model port and sockets.
    pub(crate) terminals: Vec<String>,
    /// Every binding that is absent where the component needs it.
    pub(crate) missing: Vec<String>,
    /// Every binding that could be read two ways.
    pub(crate) ambiguous: Vec<String>,
}

impl Report {
    /// The report in one line.
    pub(crate) fn text(&self) -> String {
        let mut parts = self.terminals.clone();
        parts.push(if self.missing.is_empty() {
            "missing: none".to_owned()
        } else {
            format!("missing: {}", self.missing.join("; "))
        });
        parts.push(if self.ambiguous.is_empty() {
            "ambiguous: none".to_owned()
        } else {
            format!("ambiguous: {}", self.ambiguous.join("; "))
        });
        parts.join(" · ")
    }
}

/// Every binding of `draft`. `model` is the linked model's declared ports, or why they cannot be
/// read; `placed` every occurrence of the part the sheet holds, with its sockets.
pub(crate) fn report(
    draft: &ComponentDraft,
    model: Option<Result<Vec<String>, String>>,
    placed: &[Placed],
) -> Report {
    let mut out = Report::default();
    let leads: BTreeMap<&str, [i64; 2]> = draft
        .leads
        .iter()
        .map(|l| (l.number.as_str(), l.at))
        .collect();
    let pads: BTreeMap<&str, ([i64; 2], bool)> = draft
        .pads
        .iter()
        .map(|p| (p.number.as_str(), (p.at, p.unused)))
        .collect();
    let pins: BTreeSet<&str> = draft.pins.iter().map(|p| p.number.as_str()).collect();
    let seated: Vec<&Placed> = placed.iter().filter(|p| !p.sockets.is_empty()).collect();
    if leads.is_empty() && pads.is_empty() {
        out.missing.push(
            "the package has no contact: measure its leads (Add lead) to test it on a \
             breadboard, or sketch pads for a board"
                .to_owned(),
        );
    }

    for t in draft.terminals().into_iter().filter(|t| !t.unused) {
        let on_leads: Vec<&str> = t
            .pins
            .iter()
            .map(String::as_str)
            .filter(|n| leads.contains_key(n))
            .collect();
        for pin in &t.pins {
            if !leads.is_empty() && !leads.contains_key(pin.as_str()) {
                out.missing.push(format!("pin {pin} ({}) lands on no lead", t.function));
            }
            if !pads.is_empty() && !pads.contains_key(pin.as_str()) {
                out.missing.push(format!("pin {pin} ({}) lands on no PCB pad", t.function));
            }
            for p in &seated {
                if !p.sockets.contains_key(pin) {
                    out.missing.push(format!(
                        "{}.{pin} is placed on the bench but sits in no socket",
                        p.reference
                    ));
                }
            }
        }
        let port = match (&draft.model, &t.port) {
            (None, _) => "no model linked".to_owned(),
            (Some(_), Some(port)) => format!("model port {port}"),
            (Some(link), None) => {
                out.missing.push(format!(
                    "pin {} ({}) binds no port of {}",
                    t.pins[0], t.function, link.file
                ));
                "no model port".to_owned()
            }
        };
        let sockets = if seated.is_empty() {
            "no socket until it is placed on the bench".to_owned()
        } else {
            seated
                .iter()
                .map(|p| {
                    let held: Vec<String> = t
                        .pins
                        .iter()
                        .filter_map(|n| p.sockets.get(n).map(|s| format!("{}.{n} in {s}", p.reference)))
                        .collect();
                    if held.is_empty() {
                        format!("{} in no socket", p.reference)
                    } else {
                        held.join(", ")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        out.terminals.push(format!(
            "{}: pin {} · lead {} · PCB pad {} · {port} · socket {sockets}",
            t.function,
            t.pins.join("+"),
            if on_leads.is_empty() {
                "none".to_owned()
            } else {
                on_leads.join("+")
            },
            if t.pads.is_empty() {
                "none (optional for a leaded part)".to_owned()
            } else {
                t.pads.join("+")
            },
        ));
    }

    for number in leads.keys().filter(|n| !pins.contains(*n)) {
        out.missing.push(format!("lead {number} binds no pin"));
    }
    for (number, _) in pads.iter().filter(|(n, (_, unused))| !unused && !pins.contains(*n)) {
        out.missing.push(format!("PCB pad {number} binds no pin"));
    }
    for (number, (at, _)) in &pads {
        if let Some(lead) = leads.get(number)
            && lead != at
        {
            out.ambiguous.push(format!(
                "lead {number} at ({}, {}) mm and PCB pad {number} at ({}, {}) mm: which place \
                 seats it? A pad sits under its lead",
                nm_to_mm(lead[0]),
                nm_to_mm(lead[1]),
                nm_to_mm(at[0]),
                nm_to_mm(at[1])
            ));
        }
    }

    // Two visible pins of one name: a binding by that name could take either.
    let mut named: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for pin in draft
        .pins
        .iter()
        .filter(|p| p.stacked_on.is_none() && p.name != "~")
    {
        named.entry(pin.name.as_str()).or_default().push(pin.number.as_str());
    }
    for (name, numbers) in named.iter().filter(|(_, n)| n.len() > 1) {
        out.ambiguous.push(format!(
            "pins {} are all named {name}: only their numbers tell them apart; stack one under \
             another with Join pad if they are one function, or rename them",
            numbers.join(", ")
        ));
    }

    if let Some(link) = &draft.model {
        let mut by_port: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (pin, port) in &link.ports {
            by_port.entry(port.as_str()).or_default().push(pin.as_str());
        }
        for (port, on) in by_port.iter().filter(|(_, on)| on.len() > 1) {
            out.ambiguous.push(format!(
                "pins {} are all bound to model port {port}",
                on.join(", ")
            ));
        }
        for (pin, port) in &link.ports {
            if !pins.contains(pin.as_str()) {
                out.missing.push(format!(
                    "the terminal map binds model port {port} to pin {pin}, which is not drawn"
                ));
            }
        }
        match model {
            Some(Ok(declared)) => {
                for port in &declared {
                    if !by_port.contains_key(port.as_str()) {
                        out.missing.push(format!("model port {port} of {} binds no pin", link.file));
                    }
                }
                for port in by_port.keys().filter(|p| !declared.iter().any(|d| d == *p)) {
                    out.missing.push(format!(
                        "{} declares no port {port}, which the terminal map names",
                        link.file
                    ));
                }
            }
            Some(Err(why)) => out
                .missing
                .push(format!("the model terminals of {} cannot be read: {why}", link.file)),
            None => out.missing.push(format!(
                "{} is not in this project yet, so its model terminals are unchecked: press \
                 Behavior, then Publish revision",
                link.file
            )),
        }
    }
    out
}

/// The linked model's declared ports: from the project when it holds the file, else from the
/// model just written in this editor; `None` when neither has it.
fn model_ports(shared: &Shared, draft: &ComponentDraft) -> Option<Result<Vec<String>, String>> {
    let link = draft.model.as_ref()?;
    if let Some(bytes) = shared.session.borrow().bytes_of(&link.file) {
        return Some(
            behavior::parse(bytes)
                .map(|d| d.ports)
                .map_err(|e| e.to_string()),
        );
    }
    let authored = shared.work.library.model.borrow();
    authored
        .as_ref()
        .filter(|a| a.file == link.file)
        .map(|a| Ok(a.definition.ports.clone()))
}

/// Every occurrence of `draft`'s part on the project's sheet, with the sockets the bench's
/// contact table holds for its pins.
pub(crate) fn placed(shared: &Shared, draft: &ComponentDraft) -> Vec<Placed> {
    let lib_id = format!("{LIBRARY}:{}", draft.name);
    let Ok(parts) = ProjectSheet::read(&kicad_files(shared)).and_then(|s| s.parts()) else {
        return Vec::new();
    };
    let session = shared.session.borrow();
    let contacts = circuit::bench(&session).ok().flatten().map(|(_, c)| c);
    parts
        .into_iter()
        .filter(|p| p.symbol == lib_id)
        .map(|p| Placed {
            sockets: draft
                .pins
                .iter()
                .filter_map(|pin| {
                    let socket = contacts.as_ref()?.socket_of(&p.reference, &pin.number)?;
                    Some((pin.number.clone(), socket.to_owned()))
                })
                .collect(),
            reference: p.reference,
        })
        .collect()
}

/// `Add lead`, `Remove lead` and the value `Bindings`.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let number = field(w, row, "Lead number", "1", 50.);
    let x = field(w, row, "Lead X", "0", 50.);
    let y = field(w, row, "Lead Y", "0", 50.);
    let diameter = field(w, row, "Lead diameter", "0.6", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Add lead", move |w| {
            let t = [number, x, y, diameter].map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                draft.add_lead(&t[0], &t[1], &t[2], &t[3])?;
                let lead = draft.leads.last().ok_or("no lead was added")?;
                Ok(format!(
                    "Lead {} measured at ({}, {}) mm, {} mm thick. Pin {} lands on it; a \
                     breadboard takes it, and no footprint is needed until a board is.",
                    lead.number,
                    nm_to_mm(lead.at[0]),
                    nm_to_mm(lead.at[1]),
                    nm_to_mm(lead.diameter),
                    lead.number
                ))
            });
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove lead", move |w| {
            let typed = look::field_text(w, number);
            change(w, &v, |draft| {
                draft.remove_lead(&typed)?;
                Ok(format!("Lead {} removed from the package.", typed.trim()))
            });
        });
    }
    let v = view.clone();
    look::status(w, section, "Bindings", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let Some(draft) = shared.work.library.component.borrow().clone() else {
            return Arc::from("no component open");
        };
        let model = model_ports(&shared, &draft);
        let placed = placed(&shared, &draft);
        Arc::from(report(&draft, model, &placed).text())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ecad::kicad::component::ModelLink;

    /// A leaded resistor drawn with leads and no pads: each pin on its lead, its model port and
    /// no PCB pad, nothing missing; placed as R3 with one lead in A1 and the other in no socket,
    /// the open lead is said. A second pin named A, a pad off its lead, and a model port the
    /// terminal map leaves out are each said.
    #[test]
    fn bindings_name_every_missing_and_ambiguous_one() {
        let mut draft = ComponentDraft::new("R_Leaded", "R").expect("a draft");
        draft.draw_body("5.08", "7.62").expect("a body for two pins");
        draft.add_pin("1", "A", "passive", "left").expect("pin 1");
        draft.add_pin("2", "B", "passive", "left").expect("pin 2");
        draft.add_lead("1", "0", "0", "0.6").expect("lead 1");
        draft.add_lead("2", "10.16", "0", "0.6").expect("lead 2");
        draft.link_model(Some(ModelLink {
            file: "experiments/resistor-1000-ohm.json".to_owned(),
            revision: "1".to_owned(),
            digest: String::new(),
            ports: vec![("1".to_owned(), "A".to_owned()), ("2".to_owned(), "B".to_owned())],
        }));
        let ports = || -> Option<Result<Vec<String>, String>> {
            Some(Ok(vec!["A".to_owned(), "B".to_owned()]))
        };
        let clean = report(&draft, ports(), &[]);
        assert_eq!(clean.missing, Vec::<String>::new());
        assert_eq!(clean.ambiguous, Vec::<String>::new());
        assert_eq!(
            clean.terminals,
            [
                "A: pin 1 · lead 1 · PCB pad none (optional for a leaded part) · model port A · \
                 socket no socket until it is placed on the bench",
                "B: pin 2 · lead 2 · PCB pad none (optional for a leaded part) · model port B · \
                 socket no socket until it is placed on the bench",
            ]
        );
        // The draft is accepted with no footprint at all.
        assert_eq!(draft.findings(), Vec::<String>::new());

        let placed = [Placed {
            reference: "R3".to_owned(),
            sockets: BTreeMap::from([("1".to_owned(), "A1".to_owned())]),
        }];
        let seated = report(&draft, ports(), &placed);
        assert_eq!(seated.missing, ["R3.2 is placed on the bench but sits in no socket"]);
        assert!(seated.terminals[0].ends_with("socket R3.1 in A1"), "{:?}", seated.terminals);

        // A model with a third port the map leaves out.
        let wider = report(&draft, Some(Ok(vec!["A".into(), "B".into(), "C".into()])), &[]);
        assert_eq!(
            wider.missing,
            ["model port C of experiments/resistor-1000-ohm.json binds no pin"]
        );

        // Two visible pins named A, and a pad away from its lead.
        let mut odd = draft.clone();
        odd.pins[1].name = "A".to_owned();
        odd.add_pad("1", "thru_hole", "circle", "0", "0", "1.6", "1.6", "0.8")
            .expect("pad 1");
        odd.add_pad("2", "thru_hole", "circle", "7.62", "0", "1.6", "1.6", "0.8")
            .expect("pad 2");
        let said = report(&odd, ports(), &[]);
        assert_eq!(said.ambiguous.len(), 2, "{:?}", said.ambiguous);
        assert!(said.ambiguous[0].starts_with("lead 2 at (10.16, 0) mm and PCB pad 2 at (7.62, 0) mm"));
        assert!(said.ambiguous[1].starts_with("pins 1, 2 are all named A"));
        assert!(
            odd.findings()
                .iter()
                .any(|f| f.starts_with("lead 2 at (10.16, 0) mm and pad 2 at (7.62, 0) mm disagree")),
            "{:?}",
            odd.findings()
        );

        // With no contact at all, that is the first thing missing.
        let mut bare = ComponentDraft::new("Bare", "U").expect("a draft");
        bare.add_pin("1", "IN", "passive", "left").expect("pin 1");
        let bare = report(&bare, None, &[]);
        assert!(bare.missing[0].starts_with("the package has no contact"), "{:?}", bare.missing);
    }
}
