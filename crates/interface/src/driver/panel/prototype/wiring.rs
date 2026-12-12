use super::*;
use lince_ecad::wiring::{Comparison, Location};
fn detail(l: &Location, d: &Document) -> String {
    let intended = l
        .expected
        .and_then(|id| d.design().nets.get(&id))
        .map_or("unassigned", |n| n.name.as_str());
    format!(
        "U{} terminal {} · {} · {} · pad {} · {:?} nm",
        l.pin.instance,
        l.pin.terminal,
        intended,
        l.contact.as_deref().unwrap_or("unseated"),
        l.pad,
        l.board
    )
}
pub(super) fn show(w: &mut World, body: NodeIdx, state: &State, tick: Signal<u64>) {
    let b = state.borrow();
    let row = look::wrap_row(w, body);
    action(w, row, state, tick, "Compare wiring", |b| {
        b.compare = true;
        Ok(())
    });
    action(w, row, state, tick, "Load SIGNAL and RETURN fixture", |b| {
        (b.source, b.prototype) = lince_ecad::prototype::wiring_bench()?;
        b.undo = None;
        b.turns = 0;
        b.compare = true;
        b.select(
            Tool::Inspect,
            "U1 at bb.E2 · probe a discrepancy or preview a repair.".into(),
        );
        Ok(())
    });
    if b.source.design().nets.contains_key(&2) {
        for hole in ["bb.E1", "bb.E2"] {
            let label = format!("Seat U1 at {hole}");
            action(w, row, state, tick, &label, move |b| {
                b.propose(
                    Command::Seat {
                        instance: 1,
                        pose: Seat {
                            anchor_terminal: 11,
                            anchor_hole: hole.into(),
                            quarter_turns: 0,
                        },
                    },
                    format!("Seat U1 at {hole}"),
                )
            });
        }
        for (id, ends, on, off) in [
            (
                2,
                ["bb.A2", "socket.post2"],
                "Restore RETURN",
                "Disconnect RETURN",
            ),
            (
                3,
                ["bb.B1", "bb.B2"],
                "Bridge SIGNAL and RETURN",
                "Remove bridge",
            ),
        ] {
            let existing = b.prototype.jumpers().get(&id);
            if existing.is_some_and(|wire| wire.ends[0] != ends[0] || wire.ends[1] != ends[1]) {
                continue;
            }
            let (label, cmd) = if existing.is_some() {
                (off, Command::Detach { id })
            } else {
                (
                    on,
                    Command::Attach {
                        id,
                        wire: Jumper {
                            ends: ends.map(String::from),
                            bends: vec![],
                            rgb: [64, 64, 64],
                        },
                    },
                )
            };
            action(w, row, state, tick, label, move |b| {
                b.propose(cmd.clone(), label.into())
            });
        }
    }
    if !b.compare {
        return;
    }
    let report = match Comparison::inspect(&b.source, &b.prototype, true) {
        Ok(r) => r,
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, &e);
            return;
        }
    };
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &format!("Wiring discrepancies {}", report.findings.len()),
    );
    for finding in &report.findings {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{:?} · source {} · prototype {}",
                finding.kind, report.source_revision, report.prototype_revision
            ),
        );
        for loc in &finding.locations {
            let pin = loc.pin;
            action(
                w,
                body,
                state,
                tick,
                &format!("Probe {}", detail(loc, &b.source)),
                move |b| {
                    let report = Comparison::inspect(&b.source, &b.prototype, true)?;
                    let loc = report.probe(pin, &b.source, &b.prototype)?;
                    b.status = detail(loc, &b.source);
                    Ok(())
                },
            );
        }
    }
}
