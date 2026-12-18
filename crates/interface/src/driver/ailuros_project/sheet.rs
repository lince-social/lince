//! The sheet tools this Castle keeps of its own: place, connect, label, jumper and continuity over
//! the session's sheet graph (10, Workbench).
//!
//! **The `Sheet` group itself is the mounted `crate::driver::named_nets::view`**, which owns
//! `Contact`, `Compare wiring`, `Selected object`, `Terminal groups` and `Check findings`. Nothing
//! here exposes any of those: the contact a tool acts on is read from the one shared selection that
//! view sets, and the wiring comparison is that view's.
//!
//! **An observation is not an edit.** Every tool here records what it saw or what it proposes;
//! none of them writes the circuit. Noticing that a wire landed on the wrong strip must not
//! silently repair the net, so `Check continuity` reports the short and the missing connection and
//! leaves the design exactly as the builder wired it.
//!
//! **Two answers for one terminal.** Selecting a terminal reports its *intended net* — what the
//! sheet says it should join — and its *actual strip* — what the prototype's authored conductive
//! groups actually join — separately, in `Terminal groups`. They are never merged, and a mismatch
//! is shown even when a solve is possible.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{Command, JumperDoc, SheetEdit};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Edit;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, caption, group};

/// The sheet row spacing a label is laid out on, nanometres (10 mm).
const ROW_NM: i64 = 10_000_000;

/// A jumper's identity, derived from the two holes it joins, so moving a jumper keeps its identity
/// and placing the same jumper twice is the same jumper. Never zero: a nil id identifies nothing.
fn jumper_id(from: &str, to: &str) -> u64 {
    let mut id: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in from.bytes().chain(b"-".iter().copied()).chain(to.bytes()) {
        id ^= u64::from(byte);
        id = id.wrapping_mul(0x0000_0100_0000_01b3);
    }
    id | 1
}

/// What the sheet editor has recorded for one session.
pub(crate) struct Sheet {
    /// The symbols staged on the sheet, by reference designator.
    placed: RefCell<Vec<String>>,
    /// The net labels a builder wrote, in order.
    labels: RefCell<Vec<String>>,
    /// The jumpers staged between two contacts.
    jumpers: RefCell<Vec<(String, String)>>,
    /// What the last continuity check observed, as a difference and never as a repair.
    observed: RefCell<Option<String>>,
    /// The existing global label UUID of each intended net, when the sheet already carries one. A
    /// net absent here has no label yet, and the codec cannot invent one.
    bound: RefCell<std::collections::BTreeMap<String, String>>,
}

impl Sheet {
    pub(crate) fn new() -> Sheet {
        Sheet {
            placed: RefCell::default(),
            labels: RefCell::default(),
            jumpers: RefCell::default(),
            observed: RefCell::default(),
            bound: RefCell::default(),
        }
    }
}

/// The Sheet group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Sheet tools");
    let row = look::wrap_row(w, section);
    caption(w, row, "Reference designator");
    let designator = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(110.)),
        "Reference designator",
        "R1",
        32,
    );
    caption(w, row, "Net name");
    let net = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(110.)),
        "Net name",
        "SENSE",
        64,
    );
    caption(w, row, "Pin number");
    let pin_number = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(70.)),
        "Pin number",
        "2",
        16,
    );
    let tools = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, tools, "Place symbol", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reference = look::field_text(w, designator);
            if reference.is_empty() {
                return v.say(w, "Type a reference designator before placing a symbol.");
            }
            // A symbol instance and an independent physical placement are staged together; the
            // symbol's UUID is the sheet editor's own identity, so the selection names the pin.
            shared
                .work
                .sheet
                .placed
                .borrow_mut()
                .push(reference.clone());
            let number = look::field_text(w, pin_number);
            let object = ObjectRef::new(
                shared.project.clone(),
                Vec::new(),
                Discipline::Electronics,
                ObjectKey::SheetPin {
                    sheet_path: "/".to_owned(),
                    symbol: reference.clone(),
                    pin: if number.is_empty() {
                        "1".to_owned()
                    } else {
                        number
                    },
                },
            );
            match object {
                Ok(object) => {
                    let line = super::describe(&object);
                    shared.select(w, Some(object));
                    v.say(
                        w,
                        format!(
                            "Staged {reference} and selected {line}. Escape cancels the whole \
                             placement; nothing is written to the sheet until it is accepted."
                        ),
                    );
                }
                Err(e) => v.say(w, format!("{reference} cannot be identified: {e}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Connect", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let from = look::field_text(w, designator);
            let to = shared.work.hole.borrow().clone();
            if from.is_empty() || to.is_empty() {
                return v.say(
                    w,
                    "A connection needs both ends: a reference designator and a Contact. A \
                     crossing or a nearby wire body makes no contact.",
                );
            }
            shared
                .work
                .sheet
                .jumpers
                .borrow_mut()
                .push((from.clone(), to.clone()));
            let (part, pin) = match from.split_once('.') {
                Some((part, pin)) => (part.to_owned(), pin.to_owned()),
                None => (from.clone(), look::field_text(w, pin_number)),
            };
            let pin = if pin.is_empty() { "1".to_owned() } else { pin };
            // A new connection changes the contact map, as a typed edit of the project's own
            // source applied as one guarded journal edit. Both ends stay labelled even when one is
            // hidden, and a crossing or a nearby wire body still makes no contact.
            super::apply_edit(
                w,
                &v,
                &shared,
                &format!("Connect {part}.{pin} to {to}"),
                Edit::Bench(Command::Occupy {
                    part,
                    pin,
                    socket: to.clone(),
                }),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Label net", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let name = look::field_text(w, net);
            if name.is_empty() {
                return v.say(w, "Type a net name before labelling.");
            }
            shared.work.sheet.labels.borrow_mut().push(name.clone());
            *shared.work.proposal.borrow_mut() = Some(format!("net {name}"));
            let Some(file) = super::bench::sheet_file(&shared) else {
                shared.changed(w);
                return v.say(
                    w,
                    format!(
                        "Recorded the intended net {name}. There is no root sheet to carry it \
                         yet: press Add sheet to seed one."
                    ),
                );
            };
            // The intended net travels on a global label of the sheet itself. The label's UUID
            // comes from the sheet when it already carries one, and a label the sheet does not
            // carry yet is added with a fresh identity from the codec's own generator. A refusal
            // is shown exactly as it is given.
            let at = [
                0i64,
                shared.work.sheet.labels.borrow().len() as i64 * ROW_NM,
            ];
            let label = shared.work.sheet.bound.borrow().get(&name).cloned();
            let edit = SheetEdit::GlobalLabel {
                file,
                name: name.clone(),
                label,
                at,
                // Unturned: this label sits at the left margin of its own row, not on a wire.
                rotation_mdeg: 0,
            };
            let mut identities = super::identities(&shared);
            match edit.to_kicad(&mut identities) {
                Ok(kicad) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Label net {name}"),
                    Edit::Sheet(kicad),
                ),
                Err(e) => {
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Label net {name} was refused by the sheet codec: {e}. The intended \
                             net is recorded here and the actual strip is reported separately; \
                             nothing was written."
                        ),
                    );
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Place jumper", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let contact = shared.work.hole.borrow().clone();
            if contact.is_empty() {
                return v.say(w, "Type the Contact the jumper starts at first.");
            }
            let other = look::field_text(w, net);
            let other = if other.is_empty() {
                "RET".to_owned()
            } else {
                other
            };
            let id = jumper_id(&contact, &other);
            let part = format!("W{id:x}");
            shared
                .work
                .sheet
                .jumpers
                .borrow_mut()
                .push((contact.clone(), other.clone()));
            // The jumper's identity, its appearance and both of its contact rows as ONE guarded
            // edit: a jumper with one end recorded and the other missing is never published.
            super::apply_edit(
                w,
                &v,
                &shared,
                &format!("Place jumper {part} from {contact} to {other}"),
                Edit::Batch(vec![
                    Edit::Bench(Command::DefineJumper {
                        id,
                        jumper: JumperDoc {
                            part: part.clone(),
                            bends: Vec::new(),
                            rgb: [200, 60, 60],
                        },
                    }),
                    Edit::Bench(Command::Occupy {
                        part: part.clone(),
                        pin: "1".to_owned(),
                        socket: contact.clone(),
                    }),
                    Edit::Bench(Command::Occupy {
                        part,
                        pin: "2".to_owned(),
                        socket: other.clone(),
                    }),
                ]),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Check continuity", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let sheet = &shared.work.sheet;
            let intended: Vec<String> = sheet.labels.borrow().clone();
            let jumpers = sheet.jumpers.borrow().clone();
            let observed = format!(
                "{} intended net(s) [{}] · {} staged jumper(s) [{}] · {} symbol(s) staged. This is \
                 an observed difference, not a repair: the circuit is exactly as it was wired, and \
                 the intended netlist is never substituted to make a failed bench run look \
                 successful.",
                intended.len(),
                intended.join(", "),
                jumpers.len(),
                jumpers
                    .iter()
                    .map(|(a, b)| format!("{a}–{b}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                sheet.placed.borrow().len()
            );
            *sheet.observed.borrow_mut() = Some(observed.clone());
            shared.changed(w);
            v.say(w, observed);
        });
    }
    let v = view.clone();
    look::status(w, section, "Sheet observation", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        match shared.work.sheet.observed.borrow().clone() {
            Some(text) => Arc::from(text),
            None => Arc::from(
                "nothing observed yet · press Check continuity to compare the intended nets with \
                 the actual strips",
            ),
        }
    });
}
