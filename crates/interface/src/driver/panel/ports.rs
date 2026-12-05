//! The Laboratory's typed ports page (Workspace stage 014): the native connection editor over
//! fixture B42's bench (`lince_kernel::ports`). Pick a device, then a port, then the port to
//! connect it to: the kernel's check runs before anything is accepted. An allowed connection
//! shows what it joins and its sign convention, with "Accept connection"; a refused one names its
//! offending endpoints and offers nothing to accept. Every port line comes from the shared query
//! path (`Bench::query`), as any other client reads it.

use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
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
}

impl Editor {
    pub(super) fn new() -> Result<Self, String> {
        let bench = ports::b42().map_err(|e| e.to_string())?;
        Ok(Self {
            bench,
            device: None,
            from: None,
            pending: None,
            delay: 0,
            status: FIRST.into(),
            selected: None,
            offending: Vec::new(),
            convention: None,
        })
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

pub(super) fn show(w: &mut World, body: NodeIdx, state: &State, tick: Signal<u64>) {
    let editor = state.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    look::paragraph(w, body, look::BODY, look::INK, &editor.status);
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
}
