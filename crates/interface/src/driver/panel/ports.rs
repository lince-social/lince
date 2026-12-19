//! The Laboratory's typed ports page (Workspace stage 014): the native connection editor over
//! fixture B42's bench (`lince_kernel::ports`). Pick a device, then a port, then the port to
//! connect it to: the kernel's check runs before anything is accepted. An allowed connection
//! shows what it joins and its sign convention, with "Accept connection"; a refused one names its
//! offending endpoints and offers nothing to accept. Every port line comes from the shared query
//! path (`Bench::query`), as any other client reads it.
//!
//! **Fixture B42 or a project's occurrences (02).** The page starts on fixture B42. "Project
//! occurrences" puts an open Ailuros project's keyed device placements on the bench instead
//! (`Session::port_bench`): one device per placement key, its typed ports as the kernel reads
//! them, and each mated connector already joined contact by contact where the kernel allows it.
//! The page names each device placement left off for want of a key, and each contact that does
//! not join, with the kernel's reason.

use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ailuros_project::port_bench::{Check, ProjectBench};
use lince_kernel::ports::{self, Bench, ConnectionId, DeviceId, End, Proposal, Select};

/// The page's button and title.
pub(super) const TITLE: &str = "Typed ports";
/// The delay the "Delay" control offers besides none: 1 ms.
const DELAY_NS: u64 = 1_000_000;
const FIRST: &str = "Select a device, then the port to connect from.";

pub(super) struct Editor {
    bench: Bench,
    /// The device whose ports show.
    device: Option<DeviceId>,
    /// The first port picked.
    from: Option<End>,
    pending: Option<Proposal>,
    delay: u64,
    status: String,
    /// The last picked port, as the query path describes it.
    selected: Option<String>,
    offending: Vec<String>,
    convention: Option<String>,
    /// What the source left off or refused: unkeyed devices and contacts that do not join.
    notes: Vec<String>,
}

impl Editor {
    pub(super) fn new() -> Result<Self, String> {
        let bench = ports::b42().map_err(|e| e.to_string())?;
        Ok(Self::over(bench, FIRST.into(), Vec::new()))
    }

    /// The editor over `bench`, saying `status`, with `notes` shown under it.
    pub(crate) fn over(bench: Bench, status: String, notes: Vec<String>) -> Self {
        Self {
            bench,
            device: None,
            from: None,
            pending: None,
            delay: 0,
            status,
            selected: None,
            offending: Vec::new(),
            convention: None,
            notes,
        }
    }

    /// The editor over the keyed occurrences of `project` and their mated contacts.
    pub(crate) fn of_project(project: &str, built: ProjectBench) -> Self {
        let keys: Vec<&str> = built.devices.keys().map(String::as_str).collect();
        let status = if keys.is_empty() {
            format!("Project {project} has no keyed device placement to put on the bench.")
        } else {
            format!("Project {project}: {} · {FIRST}", keys.join(", "))
        };
        let mut notes: Vec<String> = built
            .unkeyed
            .iter()
            .map(|u| {
                format!(
                    "{} has no placement key, so it is not on the bench; name it.",
                    u.definition
                )
            })
            .collect();
        for mated in &built.matings {
            for pair in &mated.contacts {
                let ends = format!(
                    "{} — {}",
                    pair.occurrence.as_deref().unwrap_or("no contact"),
                    pair.host.as_deref().unwrap_or("no contact")
                );
                let why = match &pair.check {
                    Check::Joins { .. } => continue,
                    Check::Refused { why, .. } => format!("refused: {why}"),
                    Check::Unchecked(why) => format!("not checked: {why}"),
                };
                notes.push(format!(
                    "Contact {} of {} in {} ({ends}) {why}",
                    pair.number, mated.mating.connector, mated.mating.host_connector
                ));
            }
        }
        Self::over(built.bench, status, notes)
    }

    fn clear(&mut self) {
        self.pending = None;
        self.offending.clear();
        self.convention = None;
    }

    fn pick(&mut self, end: End) {
        self.clear();
        self.selected = self
            .bench
            .query(&Select::End(end))
            .first()
            .map(|row| format!("Selected: {}", row.line()));
        match self.from.take() {
            None => {
                self.from = Some(end);
                self.status = format!(
                    "From {} · select the port to connect it to.",
                    self.bench.name(end)
                );
            }
            Some(from) => match self.bench.check(from, end, self.delay) {
                Ok(proposal) => {
                    self.status = format!("Ready: {}", proposal.summary);
                    self.convention = Some(proposal.convention.clone());
                    self.pending = Some(proposal);
                }
                Err(why) => {
                    self.status = format!("Refused before acceptance: {why}");
                    self.offending = why.endpoints();
                }
            },
        }
    }

    fn accept(&mut self) -> Result<(), String> {
        let proposal = self.pending.take().ok_or("No connection is waiting")?;
        let id = self.bench.accept(&proposal).map_err(|e| e.to_string())?;
        self.clear();
        self.status = format!("Connected as connection {}: {}", id.0, proposal.summary);
        Ok(())
    }

    fn cancel(&mut self) {
        self.clear();
        self.from = None;
        self.status = FIRST.into();
    }

    fn disconnect(&mut self, id: ConnectionId) -> Result<(), String> {
        let removed = self.bench.disconnect(id).map_err(|e| e.to_string())?;
        self.clear();
        self.from = None;
        self.status = format!(
            "Disconnected connection {}: {}",
            id.0,
            self.bench.summary(&removed)
        );
        Ok(())
    }
}

type State = Rc<RefCell<Editor>>;

fn action(
    w: &mut World,
    row: NodeIdx,
    state: &State,
    tick: Signal<u64>,
    label: &str,
    act: impl Fn(&mut Editor) -> Result<(), String> + 'static,
) {
    let state = state.clone();
    look::button(w, row, label, move |w| {
        {
            let mut editor = state.borrow_mut();
            if let Err(e) = act(&mut editor) {
                editor.status = e;
            }
        }
        let next = w.peek(tick).unwrap_or_default().wrapping_add(1);
        w.set(tick, next);
    });
}

/// Put `next` in place of the page's editor and redraw.
fn replace(w: &mut World, state: &State, tick: Signal<u64>, next: Editor) {
    *state.borrow_mut() = next;
    let after = w.peek(tick).unwrap_or_default().wrapping_add(1);
    w.set(tick, after);
}

/// The bench's source: fixture B42, or the occurrences of each open Ailuros project.
fn sources(w: &mut World, body: NodeIdx, state: &State, tick: Signal<u64>) {
    let row = look::wrap_row(w, body);
    let fixture = state.clone();
    look::button(w, row, "Fixture B42", move |w| match Editor::new() {
        Ok(next) => replace(w, &fixture, tick, next),
        Err(why) => fixture.borrow_mut().status = why,
    });
    for shared in crate::driver::ailuros_project::open_projects(w) {
        let state = state.clone();
        let label = format!("Project occurrences · {}", shared.project.0);
        look::button(w, row, &label, move |w| {
            let built = shared.session.borrow().port_bench();
            match built {
                Ok(built) => {
                    let next = Editor::of_project(&shared.project.0, built);
                    replace(w, &state, tick, next);
                }
                Err(why) => {
                    state.borrow_mut().status = format!("Project occurrences: {why}");
                    let after = w.peek(tick).unwrap_or_default().wrapping_add(1);
                    w.set(tick, after);
                }
            }
        });
    }
}

pub(super) fn show(w: &mut World, body: NodeIdx, state: &State, tick: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, TITLE);
    sources(w, body, state, tick);
    let editor = state.borrow();
    look::paragraph(w, body, look::BODY, look::INK, &editor.status);
    for note in &editor.notes {
        look::paragraph(w, body, look::SMALL, look::INK, note);
    }
    if !editor.offending.is_empty() {
        let line = format!("Offending endpoints: {}", editor.offending.join(", "));
        look::paragraph(w, body, look::BODY, look::INK, &line);
    }
    if let Some(convention) = &editor.convention {
        let line = format!("Sign convention: {convention}");
        look::paragraph(w, body, look::BODY, look::INK, &line);
    }
    if let Some(selected) = &editor.selected {
        look::paragraph(w, body, look::SMALL, look::INK, selected);
    }

    let row = look::wrap_row(w, body);
    if editor.pending.is_some() {
        action(w, row, state, tick, "Accept connection", Editor::accept);
    }
    if editor.pending.is_some() || editor.from.is_some() {
        action(w, row, state, tick, "Cancel connection", |e| {
            e.cancel();
            Ok(())
        });
    }
    let delay = if editor.delay == 0 { "none" } else { "1 ms" };
    action(w, row, state, tick, &format!("Delay: {delay}"), |e| {
        e.delay = if e.delay == 0 { DELAY_NS } else { 0 };
        e.clear();
        Ok(())
    });

    let row = look::wrap_row(w, body);
    for (id, device) in editor.bench.devices() {
        action(w, row, state, tick, &device.name, move |e| {
            e.device = Some(id);
            Ok(())
        });
    }
    if let Some(id) = editor.device {
        let row = look::wrap_row(w, body);
        if let Some((_, device)) = editor.bench.devices().find(|&(d, _)| d == id) {
            for port in &device.interface.ports {
                let end = End {
                    device: id,
                    port: port.id,
                };
                action(w, row, state, tick, &editor.bench.name(end), move |e| {
                    e.pick(end);
                    Ok(())
                });
            }
        }
    }

    for (id, connection) in editor.bench.connections() {
        let line = format!("Connection {} · {}", id.0, editor.bench.summary(connection));
        look::paragraph(w, body, look::SMALL, look::INK, &line);
        let row = look::wrap_row(w, body);
        action(
            w,
            row,
            state,
            tick,
            &format!("Disconnect {}", id.0),
            move |e| e.disconnect(id),
        );
    }
    for node in editor.bench.nodes() {
        let line = editor.bench.node_line(&node);
        look::paragraph(w, body, look::SMALL, look::INK, &line);
    }
    for line in editor.bench.diagnose() {
        look::paragraph(w, body, look::SMALL, look::MUTED, &line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(editor: &mut Editor, device: &str, port: &str) {
        let end = editor.bench.end(device, port).expect("fixture B42 has it");
        editor.pick(end);
    }

    #[test]
    fn the_editor_connects_compatible_ports_and_names_refused_endpoints() {
        let mut editor = Editor::new().expect("fixture B42");
        pick(&mut editor, "Sensor A", "detected");
        assert_eq!(
            editor.selected.as_deref(),
            Some(
                "Selected: Sensor A.detected · signal out · across Signal value (truth value) · no through quantity"
            )
        );
        pick(&mut editor, "Gate", "a");
        assert_eq!(
            editor.status,
            "Ready: Sensor A.detected → Gate.a · truth value, no conversion"
        );
        editor.accept().expect("accepted");
        assert_eq!(
            editor.status,
            "Connected as connection 1: Sensor A.detected → Gate.a · truth value, no conversion"
        );
        pick(&mut editor, "Sensor A", "distance");
        pick(&mut editor, "Camera", "focus");
        assert!(editor.pending.is_none(), "nothing to accept");
        assert_eq!(
            editor.offending,
            ["Sensor A.distance", "Camera.focus"],
            "{}",
            editor.status
        );
        pick(&mut editor, "Supply", "+");
        pick(&mut editor, "Lamp", "case");
        assert_eq!(
            editor.status,
            "Refused before acceptance: Different domains: Supply.+ is Electrical, Lamp.case is Thermal"
        );
        pick(&mut editor, "Supply", "+");
        pick(&mut editor, "Lamp", "+");
        assert_eq!(
            editor.convention.as_deref(),
            Some(
                "Electrical: Voltage (V) equal at the node; Current (A) positive into each device at its terminal, summing to zero at the node"
            )
        );
        editor.accept().expect("accepted");
        let first = ConnectionId(1);
        editor.disconnect(first).expect("removed");
        assert_eq!(editor.bench.connections().count(), 1);
    }

    /// 02: "Project occurrences" puts a project's keyed device placements on the bench in place
    /// of B42, with the head's plug mated into the host's socket contact by contact. Contact 4
    /// joins two inputs, which the kernel refuses by name; contact 5 has no partner.
    #[test]
    fn project_occurrences_replace_b42_and_name_the_contact_that_does_not_join() {
        use lince_ailuros_project::connectors::{
            self, Change, Connector, Evidence, Exact, Frame, Gender, Mating,
        };
        use lince_ailuros_project::session::{Edit, Seed, Session};
        use lince_scene::doc::{
            Decimal, Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port,
            Pose, TerminalKind,
        };
        use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
        use lince_scene::model::Text;

        fn device(key: RevisionId, name: &str, ports: &[(&str, Option<Direction>)]) -> DocOp {
            let mut ids: Vec<PortId> = ports.iter().map(|_| PortId::generate()).collect();
            ids.sort();
            let ports = ports
                .iter()
                .zip(ids)
                .map(|((port, way), id)| match way {
                    Some(way) => Port::directed(id, Text::from(*port), *way, Text::from("V")),
                    None => Port::terminal(
                        id,
                        Text::from(*port),
                        TerminalKind::Electrical,
                        Text::from(*port),
                    ),
                })
                .collect();
            DocOp::Define {
                key,
                definition: Definition {
                    part: ObjectId::generate(),
                    name: Text::from(name),
                    kind: DefinitionKind::Device {
                        interface: Interface { revision: 1, ports },
                    },
                    source: None,
                    requires: Vec::new(),
                    local_only: false,
                    slots: Default::default(),
                },
            }
        }
        fn place(slot: SlotId, design: RevisionId, key: &str) -> DocOp {
            DocOp::Place {
                slot,
                placement: Placement {
                    key: Some(Text::from(key)),
                    ..Placement::new(design, Pose::IDENTITY)
                },
            }
        }
        fn connector(design: RevisionId, name: &str, gender: Gender, text: &str) -> Connector {
            let zero = Exact(Decimal {
                mantissa: 0,
                scale: 0,
            });
            let evidence = Evidence {
                source: "drawing 4".to_owned(),
                revision: 1,
            };
            Connector {
                design,
                name: name.to_owned(),
                gender,
                keyed: true,
                mechanics: Default::default(),
                terms: Default::default(),
                frame: Frame {
                    origin: [zero; 3],
                    turn: [zero; 3],
                },
                contacts: connectors::parse_contacts(text, &evidence).expect("contacts"),
            }
        }
        fn apply(session: &mut Session, edit: Edit) {
            let preview = session.preview(&edit).expect("the edit previews");
            session.apply(preview).expect("the edit applies");
        }

        let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
        let (host_design, head_design) = (RevisionId::generate(), RevisionId::generate());
        let (host, head) = (SlotId::generate(), SlotId::generate());
        let input = Some(Direction::Input);
        apply(
            &mut session,
            Edit::Scene(vec![
                device(
                    host_design,
                    "Bench host",
                    &[("V5", None), ("GND", None), ("SENSE", input), ("FAULT", input)],
                ),
                device(
                    head_design,
                    "Sense head",
                    &[
                        ("V5", None),
                        ("GND", None),
                        ("SENSE", Some(Direction::Output)),
                        ("FAULT", input),
                        ("TEMP", None),
                    ],
                ),
                place(host, host_design, "host"),
                place(head, head_design, "head-test"),
            ]),
        );
        apply(
            &mut session,
            Edit::Batch(vec![
                Edit::Connector(Change::Define(connector(
                    host_design,
                    "J1",
                    Gender::Socket,
                    "1 V5 supply; 2 GND return; 3 SENSE signal-in; 4 FAULT signal-in",
                ))),
                Edit::Connector(Change::Define(connector(
                    head_design,
                    "P1",
                    Gender::Plug,
                    "1 V5 supply; 2 GND return; 3 SENSE signal-out; 4 FAULT signal-in; \
                     5 TEMP terminal",
                ))),
                Edit::Connector(Change::Mate(Mating {
                    occurrence: head,
                    connector: "P1".to_owned(),
                    host,
                    host_connector: "J1".to_owned(),
                })),
            ]),
        );

        let built = session.port_bench().expect("the project's bench builds");
        let editor = Editor::of_project("Rig", built);
        let names: Vec<&str> = editor.bench.devices().map(|(_, d)| d.name.as_str()).collect();
        assert_eq!(names, ["head-test", "host"], "the project's keys, not B42's devices");
        assert!(
            editor.status.starts_with("Project Rig: head-test, host"),
            "{}",
            editor.status
        );
        assert_eq!(editor.bench.connections().count(), 3, "contacts 1 to 3 are joined");
        let four = editor
            .notes
            .iter()
            .find(|note| note.starts_with("Contact 4 of P1 in J1"))
            .unwrap_or_else(|| panic!("contact 4 is named: {:?}", editor.notes));
        assert!(
            four.contains("head-test.FAULT — host.FAULT") && four.contains("refused"),
            "{four}"
        );
        let five = "Contact 5 of P1 in J1 (head-test.TEMP — no contact) not checked";
        assert!(
            editor.notes.iter().any(|note| note.starts_with(five)),
            "{:?}",
            editor.notes
        );
    }
}
