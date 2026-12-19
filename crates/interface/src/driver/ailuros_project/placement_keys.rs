//! **Placement keys** (02, "A binding names a terminal by its occurrence's local placement key and
//! its port's name"): the key the endpoints hang on, set on the selected placement, and every
//! bound terminal as the project resolves it now.
//!
//! - `Placement key` and `Name placement` give the selected placement (`Select placement` in
//!   Physical units, `Select copy`, or a placement chosen in any view) the typed key through
//!   `lince_ailuros_project::endpoints::name`, as one guarded `Edit::Scene`. An empty field takes
//!   the key away. A refusal (another placement holds the key, the key is unchanged, no placement
//!   is selected) is said in the session's own words, verbatim.
//! - `Endpoints` lists `Session::endpoints`: per binding its `key.port`, the kernel `End` and
//!   `Port`, and the sheet pin, bench socket and board pads, each found, lost (with why) or
//!   unbound. A lost side is never re-pointed: rebinding is explicit.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::Error;
use lince_ailuros_project::endpoints::{self, Endpoint, Link};
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::{DocOp, Document};
use lince_scene::ids::SlotId;

use super::{Castle, NO_PROJECT, apply_edit, caption, group};

/// The field, the button and the list.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Placement keys");
    let row = look::wrap_row(w, section);
    caption(w, row, "Placement key");
    let key = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(160.)),
        "Placement key",
        "",
        64,
    );
    {
        let v = view.clone();
        look::button(w, row, "Name placement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, key);
            let slot = match shared.selected().map(|object| object.key) {
                Some(ObjectKey::Placement(slot)) => slot,
                _ => {
                    return v.say(
                        w,
                        "Name placement: select a placement first (Select placement, Select copy, \
                         or a placement in any view); a key names a placement, not a design",
                    );
                }
            };
            let answered = named(shared.session.borrow().scene(), slot, &typed);
            match answered {
                Ok(ops) => apply_edit(w, &v, &shared, "Name placement", Edit::Scene(ops)),
                Err(why) => v.say(w, format!("Name placement was refused: {why}")),
            }
        });
    }
    let v = view.clone();
    look::status(w, section, "Endpoints", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from(NO_PROJECT);
        };
        let _ = w.get(shared.turn);
        Arc::from(listed(&shared.session.borrow()))
    });
}

/// The ops that key `slot` as `typed`, or take its key away when `typed` is blank; or the
/// session's refusal, verbatim.
pub(crate) fn named(doc: &Document, slot: SlotId, typed: &str) -> Result<Vec<DocOp>, String> {
    let key = Some(typed.trim()).filter(|k| !k.is_empty());
    endpoints::name(doc, slot, key).map_err(words)
}

/// Every bound terminal, one line each, or why none resolves.
pub(crate) fn listed(session: &Session) -> String {
    match session.endpoints() {
        Err(e) => format!("The endpoints do not resolve: {}", words(e)),
        Ok(resolved) if resolved.endpoints.is_empty() => format!(
            "{} keyed device(s) · no bound terminal: assembly/bindings.json binds none",
            resolved.devices.len()
        ),
        Ok(resolved) => resolved
            .endpoints
            .iter()
            .map(line)
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// One terminal: `key.port`, the kernel end and port, then each other editor's side.
fn line(one: &Endpoint) -> String {
    let sheet = match &one.sheet {
        Link::Found(pin) => format!("sheet {} pin {} found", pin.reference, pin.pin),
        Link::Lost(why) => format!("sheet pin lost ({why})"),
        Link::Unbound => "sheet pin unbound".to_owned(),
    };
    let socket = match (&one.sheet, &one.socket) {
        (_, Some(socket)) => format!("socket {socket} found"),
        (Link::Lost(_), None) => "socket lost (it follows the lost sheet pin)".to_owned(),
        (Link::Found(_), None) => "socket unbound (the contact table places no lead)".to_owned(),
        (Link::Unbound, None) => "socket unbound".to_owned(),
    };
    let pads = match &one.pads {
        Link::Found(found) => format!("pads {} on {} found", found.pads.join(", "), found.board),
        Link::Lost(why) => format!("pads lost ({why})"),
        Link::Unbound => "pads unbound".to_owned(),
    };
    format!(
        "{}.{} · kernel End {}:{} · Port {} {} · {sheet} · {socket} · {pads}",
        one.occurrence, one.port, one.end.device.0, one.end.port, one.kernel.id, one.kernel.name
    )
}

/// A refusal in the session's words, without the error's own prefix.
fn words(e: Error) -> String {
    match e {
        Error::Refused(why) => why,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use lince_scene::doc::{Definition, DefinitionKind, Interface, Placement, Port, Pose, TerminalKind};
    use lince_scene::ids::{ObjectId, PortId, RevisionId};
    use lince_scene::model::Text;

    use super::*;

    /// On the Divider card a device is placed without a key; `Name placement` keys it
    /// `head-test`, and the card's own binding then resolves to J1 pin 2, socket A2 and pad 2.
    /// A second placement may not take the same key, and a blank key takes it away.
    #[test]
    fn naming_a_placement_resolves_the_cards_binding_to_its_pin_socket_and_pad() {
        let mut session = super::super::validated(super::super::EXAMPLE.to_vec(), "Divider.ailuros")
            .expect("the card opens")
            .session;
        let (device, slot, other, sense) = (
            RevisionId::generate(),
            SlotId::generate(),
            SlotId::generate(),
            PortId::generate(),
        );
        let definition = Definition {
            part: ObjectId::generate(),
            name: Text::from("Head test"),
            kind: DefinitionKind::Device {
                interface: Interface {
                    revision: 1,
                    ports: vec![Port::terminal(
                        sense,
                        Text::from("sense"),
                        TerminalKind::Electrical,
                        Text::from("divided voltage"),
                    )],
                },
            },
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: Default::default(),
        };
        let edit = |session: &mut Session, ops: Vec<DocOp>| {
            let preview = session.preview(&Edit::Scene(ops)).expect("it previews");
            session.apply(preview).expect("it applies");
        };
        edit(
            &mut session,
            vec![
                DocOp::Define {
                    key: device,
                    definition,
                },
                DocOp::Place {
                    slot,
                    placement: Placement::new(device, Pose::IDENTITY),
                },
                DocOp::Place {
                    slot: other,
                    placement: Placement::new(device, Pose::IDENTITY),
                },
            ],
        );
        let ops = named(session.scene(), slot, " head-test ").expect("the key is new");
        edit(&mut session, ops);

        let resolved = session.endpoints().expect("the card's binding resolves");
        let one = resolved.get("head-test", "sense").expect("head-test.sense");
        let pin = one.sheet.found().expect("J1 pin 2 is on the sheet");
        assert_eq!((&*pin.reference, &*pin.pin), ("J1", "2"));
        assert_eq!(one.socket.as_deref(), Some("A2"));
        assert_eq!(one.pads.found().map(|p| p.pads.clone()), Some(vec!["2".to_owned()]));
        let said = listed(&session);
        for wanted in [
            "head-test.sense · kernel End 0:0",
            "sheet J1 pin 2 found",
            "socket A2 found",
            "pads 2 on divider.kicad_pcb found",
        ] {
            assert!(said.contains(wanted), "{wanted} in {said}");
        }

        // The other placement may not take the key; the refusal is the session's own words.
        let why = named(session.scene(), other, "head-test").expect_err("the key is taken");
        assert!(why.contains("already names placement"), "{why}");
        // A blank key takes it away, and the binding no longer finds its placement.
        let ops = named(session.scene(), slot, "  ").expect("the key is taken away");
        edit(&mut session, ops);
        assert!(session.endpoints().map(|r| r.get("head-test", "sense").is_none()).unwrap_or(true));
    }
}
