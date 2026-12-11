//! Explicit contact selection for the Laboratory's in-memory prototype fixture.
//! All edits preview and commit through the same ECAD API as the text bench.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Document, Id, Point, Result,
    prototype::{Command, Jumper, Layout, Prototype, Seat, Surface, Tip, Undo, demo_document},
};
use std::{cell::RefCell, rc::Rc};

mod wiring;

enum Tool {
    Inspect,
    Seat(Id, Id),
    Wire(Option<String>),
    Bend(Id),
    Reconnect(Id, Tip),
}

pub(super) struct Bench {
    compare: bool,
    busy: bool,
    source: Document,
    prototype: Prototype,
    tool: Tool,
    turns: u8,
    pending: Option<Command>,
    undo: Option<Undo>,
    status: String,
}

impl Bench {
    pub(super) fn new() -> Result<Self> {
        let source = demo_document()?;
        Ok(Self {
            prototype: Prototype::new(115, &source),
            source,
            compare: false,
            busy: false,
            tool: Tool::Inspect,
            turns: 0,
            pending: None,
            undo: None,
            status: "Select a hole to inspect its contact group and net.".into(),
        })
    }

    fn select(&mut self, tool: Tool, status: String) {
        self.pending = None;
        self.tool = tool;
        self.status = status;
    }

    fn propose(&mut self, command: Command, label: String) -> Result<()> {
        self.pending = None;
        let preview = self
            .prototype
            .preview(&self.source, self.prototype.revision(), &command)?;
        let mut changes = vec![label];
        for (pin, old, new) in preview.changes {
            changes.push(format!(
                "U{}/{}: {} → {}",
                pin.instance,
                pin.terminal,
                old.as_deref().unwrap_or("free"),
                new.as_deref().unwrap_or("free")
            ));
        }
        self.status = changes.join(" · ");
        self.pending = Some(command);
        Ok(())
    }

    fn hole(&mut self, name: &str, at: Point, group: &str) -> Result<()> {
        match &self.tool {
            Tool::Inspect => {
                let topology = self.prototype.topology(&self.source)?;
                let net = topology.hole_net[name];
                let pins = topology.nets[&net]
                    .pins
                    .iter()
                    .map(|p| format!("U{}/{}", p.instance, p.terminal))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.status = format!("{name} · {group} · net {net} · terminals [{}]", pins);
                Ok(())
            }
            Tool::Seat(id, terminal) => self.propose(
                Command::Seat {
                    instance: *id,
                    pose: Seat {
                        anchor_terminal: *terminal,
                        anchor_hole: name.into(),
                        quarter_turns: self.turns,
                    },
                },
                format!("Seat U{id} at {name}"),
            ),
            Tool::Wire(None) => {
                self.select(
                    Tool::Wire(Some(name.into())),
                    format!("Start {name} · select the other endpoint."),
                );
                Ok(())
            }
            Tool::Wire(Some(start)) => {
                let id = self
                    .prototype
                    .jumpers()
                    .last_key_value()
                    .map_or(Some(1), |(last, _)| last.checked_add(1))
                    .ok_or("jumper ID exhausted")?;
                self.propose(
                    Command::Attach {
                        id,
                        wire: Jumper {
                            ends: [start.clone(), name.into()],
                            bends: vec![],
                            rgb: [36, 110, 155],
                        },
                    },
                    format!("Connect {start} to {name}"),
                )
            }
            Tool::Bend(id) => {
                let wire = self
                    .prototype
                    .jumpers()
                    .get(id)
                    .ok_or("jumper unavailable")?;
                self.propose(
                    Command::Reshape {
                        id: *id,
                        bends: vec![at],
                        rgb: wire.rgb,
                    },
                    format!("Route jumper {id} via {name}; keep both endpoints"),
                )
            }
            Tool::Reconnect(id, tip) => self.propose(
                Command::Reconnect {
                    id: *id,
                    tip: *tip,
                    hole: name.into(),
                },
                format!("Move jumper {id} endpoint to {name}"),
            ),
        }
    }
}

type State = Rc<RefCell<Bench>>;

fn action(
    w: &mut World,
    row: NodeIdx,
    state: &State,
    tick: Signal<u64>,
    label: &str,
    act: impl Fn(&mut Bench) -> Result<()> + 'static,
) {
    let state = state.clone();
    look::button(w, row, label, move |w| {
        {
            let mut bench = state.borrow_mut();
            if let Err(e) = act(&mut bench) {
                bench.status = e;
            }
        }
        let next = w.peek(tick).unwrap_or_default().wrapping_add(1);
        w.set(tick, next);
    });
}

pub(super) fn show(w: &mut World, body: NodeIdx, state: &State, tick: Signal<u64>) {
    if state.borrow().busy {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            "Reading OPA2-DIP8 in the confined DC worker…",
        );
        return;
    }
    let opamp = state.borrow().source.design().parts.contains_key(&130);
    let row = look::wrap_row(w, body);
    for (label, swap) in [
        ("Load OPA2-DIP8", None),
        ("Probe pins 1 and 7", None),
        ("Swap inputs 2 and 3", Some(true)),
        ("Repair inputs", Some(false)),
    ] {
        let load = label == "Load OPA2-DIP8";
        if !load && !opamp {
            continue;
        }
        let state = state.clone();
        look::button(w, row, label, move |w| {
            let mut b = state.borrow_mut();
            if b.busy {
                return;
            }
            b.busy = true;
            let current = (!load).then(|| (b.source.clone(), b.prototype.clone()));
            let landing = state.clone();
            crate::study_waiter::wait(
                w,
                move || -> Result<_> {
                    let (doc, mut p) = match current {
                        Some(pair) => pair,
                        None => super::opamp::load()?,
                    };
                    if let Some(swap) = swap {
                        super::opamp::wire(&doc, &mut p, swap)?;
                    }
                    let status = match super::opamp::probe(&doc, &p) {
                        Ok((title, detail)) => format!("{title} · {detail}"),
                        Err(e) => e,
                    };
                    Ok((doc, p, status))
                },
                move |w, result| {
                    let mut b = landing.borrow_mut();
                    b.busy = false;
                    match result {
                        Ok((doc, p, status)) => {
                            b.source = doc;
                            b.prototype = p;
                            b.compare = false;
                            b.undo = None;
                            b.turns = 0;
                            b.select(Tool::Inspect, status);
                        }
                        Err(e) => b.status = e,
                    }
                    drop(b);
                    let next = w.peek(tick).unwrap_or_default().wrapping_add(1);
                    w.set(tick, next);
                },
            );
            drop(b);
            let next = w.peek(tick).unwrap_or_default().wrapping_add(1);
            w.set(tick, next);
        });
    }
    wiring::show(w, body, state, tick);
    let bench = state.borrow();
    look::label(w, body, look::TITLE, look::INK, "Physical prototype");
    look::paragraph(w, body, look::BODY, look::INK, &bench.status);
    let row = look::wrap_row(w, body);
    for &id in bench.source.design().instances.keys() {
        let part = &bench.source.design().parts[&bench.source.design().instances[&id].part];
        let Some((&anchor, _)) = part.terminals.iter().find(|(_, t)| t.pin == "1") else {
            continue;
        };
        action(w, row, state, tick, &format!("Seat U{id}"), move |b| {
            b.select(
                Tool::Seat(id, anchor),
                format!("Select a hole for terminal {anchor} of U{id}."),
            );
            Ok(())
        });
        if bench.prototype.seats().contains_key(&id) {
            action(w, row, state, tick, &format!("Remove U{id}"), move |b| {
                b.propose(Command::Unseat { instance: id }, format!("Unseat U{id}"))
            });
        }
    }
    action(
        w,
        row,
        state,
        tick,
        &format!("Rotate · {}°", 90 * u16::from(bench.turns)),
        |b| {
            b.turns = (b.turns + 1) % 4;
            b.pending = None;
            b.status = format!(
                "Orientation {}°. Select the anchor hole to preview.",
                90 * u16::from(b.turns)
            );
            Ok(())
        },
    );
    action(w, row, state, tick, "New jumper", |b| {
        b.select(Tool::Wire(None), "Select the first endpoint.".into());
        Ok(())
    });
    action(w, row, state, tick, "Inspect contact", |b| {
        b.select(Tool::Inspect, "Select a contact.".into());
        Ok(())
    });
    if bench.pending.is_some() {
        action(w, row, state, tick, "Accept edit", |b| {
            let cmd = b.pending.as_ref().ok_or("no pending edit")?;
            b.undo = Some(b.prototype.accept(&b.source, b.prototype.revision(), cmd)?);
            b.select(
                Tool::Inspect,
                format!("Accepted revision {}.", b.prototype.revision()),
            );
            Ok(())
        });
        action(w, row, state, tick, "Cancel edit", |b| {
            b.select(Tool::Inspect, "Preview cancelled.".into());
            Ok(())
        });
    }
    if bench.undo.is_some() {
        action(w, row, state, tick, "Undo edit", |b| {
            b.prototype
                .undo(&b.source, b.undo.as_ref().ok_or("no accepted edit")?)?;
            b.undo = None;
            b.select(
                Tool::Inspect,
                format!("Restored at revision {}.", b.prototype.revision()),
            );
            Ok(())
        });
    }
    for (id, seat) in bench.prototype.seats() {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "U{id} · lead {} in {} · {}°",
                seat.anchor_terminal,
                seat.anchor_hole,
                90 * u16::from(seat.quarter_turns)
            ),
        );
    }
    let layout = Layout::bench();
    for (surface, title) in [
        (Surface::Breadboard, "Breadboard"),
        (Surface::Socket, "Socket"),
        (Surface::SocketPost, "Socket breakout posts"),
        (Surface::Perfboard, "Perfboard"),
    ] {
        look::label(w, body, look::BODY, look::INK, title);
        let mut holes: Vec<_> = layout
            .holes()
            .iter()
            .filter(|(_, h)| h.surface == surface)
            .collect();
        holes.sort_by_key(|(_, h)| (h.at[1], h.at[0]));
        for line in holes.chunk_by(|a, b| a.1.at[1] == b.1.at[1]) {
            let row = look::wrap_row(w, body);
            for &(name, hole) in line {
                let at = hole.at;
                let group = hole.group.clone();
                let key = name.clone();
                action(w, row, state, tick, name, move |b| b.hole(&key, at, &group));
            }
        }
    }
    for (&id, wire) in bench.prototype.jumpers() {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Jumper {id} · {} → {} · bends (nm) {:?}",
                wire.ends[0], wire.ends[1], wire.bends
            ),
        );
        let row = look::wrap_row(w, body);
        action(w, row, state, tick, "Set bend", move |b| {
            b.select(Tool::Bend(id), "Select the bend position.".into());
            Ok(())
        });
        for (tip, label) in [(Tip::Start, "Move start"), (Tip::End, "Move end")] {
            action(w, row, state, tick, label, move |b| {
                b.select(Tool::Reconnect(id, tip), "Select a new endpoint.".into());
                Ok(())
            });
        }
        action(w, row, state, tick, "Detach jumper", move |b| {
            b.propose(Command::Detach { id }, format!("Detach jumper {id}"))
        });
    }
}
