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
                &format!("Probe U{} terminal {}", pin.instance, pin.terminal),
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
