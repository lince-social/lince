//! The Laboratory's named nets bench (Workspace stage 066): fixture B43's schematic
//! (`lince_ecad`) saved, reopened and compared with a circuit specified apart from it.
//!
//! The independent circuit is the sensor/controller of B43 written out by hand here: five named
//! nets over twelve terminals (J1 the supply connector, S1 the sensor, U1 the timer, Q1 the
//! driver, D1 the indicator, J2 the output). The bench saves the design, reopens the saved bytes
//! and compares every net's membership; it finds where the displayed wires cross and shows that a
//! crossing without a junction joins nothing; it selects U1's pin 4 and follows it through the
//! reopen (symbol pin, footprint pad, model pin, net and both positions); then disconnects it,
//! has a stale edit refused and undoes the disconnection as a new revision.

use std::collections::BTreeSet;

use lince_ecad::{Design, Document, Pin, Point};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Named nets";

const B43: &[u8] = include_bytes!("../../../ecad/tests/fixtures/b43.json");

/// The independent circuit: each net's name and its terminals as (instance label, symbol pin).
const CIRCUIT: [(&str, &[(&str, &str)]); 5] = [
    ("VCC", &[("J1", "1"), ("U1", "1")]),
    ("GND", &[("J1", "2"), ("U1", "2"), ("D1", "2")]),
    ("STIM", &[("S1", "1"), ("U1", "3")]),
    ("TIMER", &[("U1", "4"), ("Q1", "1")]),
    ("DRIVE", &[("Q1", "2"), ("D1", "1"), ("J2", "1")]),
];

fn mm(p: Point) -> String {
    format!("({:.3}, {:.3}) mm", p[0] as f64 / 1e6, p[1] as f64 / 1e6)
}

/// A terminal as the schematic names it: the instance's label and the symbol's pin.
fn named(d: &Design, pin: Pin) -> Option<(String, String)> {
    let inst = d.instances.get(&pin.instance)?;
    let terminal = d.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
    Some((inst.label.clone(), terminal.pin.clone()))
}

/// Where two straight segments cross (strictly inside both), nm.
fn crossing(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    let f = |p: Point| [p[0] as f64, p[1] as f64];
    let ([p, q], [r, s]) = ([f(a[0]), f(a[1])], [f(b[0]), f(b[1])]);
    let d = (q[0] - p[0]) * (s[1] - r[1]) - (q[1] - p[1]) * (s[0] - r[0]);
    if d == 0.0 {
        return None;
    }
    let t = ((r[0] - p[0]) * (s[1] - r[1]) - (r[1] - p[1]) * (s[0] - r[0])) / d;
    let u = ((r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])) / d;
    ((0.0..1.0).contains(&t) && t > 0.0 && (0.0..1.0).contains(&u) && u > 0.0).then(|| {
        [
            (p[0] + t * (q[0] - p[0])).round() as i64,
            (p[1] + t * (q[1] - p[1])).round() as i64,
        ]
    })
}

/// "Named nets": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let mut doc = match Document::reopen(B43) {
        Ok(doc) => doc,
        Err(e) => return (format!("Named nets: fixture B43 did not open: {e}"), out),
    };
    let reopened = match doc.save().and_then(|bytes| Document::reopen(&bytes)) {
        Ok(r) => r,
        Err(e) => {
            return (
                format!("Named nets: the saved design did not reopen: {e}"),
                out,
            );
        }
    };
    let saved = reopened.design();
    out.push(format!(
        "Fixture B43 saved and reopened · revision {} · {} instances · {} named nets · {} wires",
        reopened.revision(),
        saved.instances.len(),
        saved.nets.len(),
        saved.wires.len()
    ));

    // Every net of the saved graph against the independent circuit.
    let mut matching = 0;
    let mut terminals = 0;
    for (name, pins) in CIRCUIT {
        let expected: BTreeSet<(String, String)> = pins
            .iter()
            .map(|(i, p)| (i.to_string(), p.to_string()))
            .collect();
        let found: Option<BTreeSet<(String, String)>> = saved
            .nets
            .values()
            .find(|n| n.name == name)
            .map(|n| n.pins.iter().filter_map(|&p| named(saved, p)).collect());
        let same = found.as_ref() == Some(&expected);
        matching += usize::from(same);
        terminals += expected.len();
        let shown: Vec<String> = found
            .unwrap_or_default()
            .iter()
            .map(|(i, p)| format!("{i}.{p}"))
            .collect();
        out.push(format!(
            "{name} · {} · {}",
            shown.join(", "),
            if same {
                "as specified"
            } else {
                "differs from the specification"
            }
        ));
    }
    let graph = matching == CIRCUIT.len() && saved.nets.len() == CIRCUIT.len();
    out.push(format!(
        "Saved net graph {} the independent circuit: {matching} of {} nets, {terminals} terminals",
        if graph { "equals" } else { "differs from" },
        CIRCUIT.len()
    ));

    // Displayed wires that cross without a junction join nothing.
    let mut crossings = 0;
    let wires: Vec<_> = saved.wires.iter().collect();
    for (i, (ia, a)) in wires.iter().enumerate() {
        for (ib, b) in &wires[i + 1..] {
            for sa in a.path.windows(2) {
                for sb in b.path.windows(2) {
                    let Some(at) = crossing([sa[0], sa[1]], [sb[0], sb[1]]) else {
                        continue;
                    };
                    let name = |net: u64| {
                        saved
                            .nets
                            .get(&net)
                            .map_or("an unnamed net".to_string(), |n| n.name.clone())
                    };
                    let shared = saved
                        .nets
                        .get(&a.net)
                        .zip(saved.nets.get(&b.net))
                        .is_some_and(|(x, y)| x.pins.intersection(&y.pins).next().is_some());
                    if a.net != b.net && !shared {
                        crossings += 1;
                    }
                    out.push(format!(
                        "Wires {ia} ({}) and {ib} ({}) cross at {} without a junction: {}",
                        name(a.net),
                        name(b.net),
                        mm(at),
                        if a.net != b.net && !shared {
                            "the nets stay apart"
                        } else {
                            "the nets are joined"
                        }
                    ));
                }
            }
        }
    }

    // A selected terminal followed through the reopen.
    let pin = Pin {
        instance: 3,
        terminal: 4,
    };
    let net_name = |d: &Design, net: Option<u64>| {
        net.and_then(|n| d.nets.get(&n))
            .map_or("no net".to_string(), |n| n.name.clone())
    };
    let before = doc.design().select(pin);
    let after = saved.select(pin);
    let followed = before.is_some() && before == after;
    if let Some(s) = &after {
        out.push(format!(
            "Selected U1 pin {} · pad {} · model pin {} · net {} · schematic {} · board {} · {}",
            s.symbol_pin,
            s.footprint_pad,
            s.model_pin.unwrap_or("none"),
            net_name(saved, s.net),
            mm(s.schematic_at),
            mm(s.board_at),
            if followed {
                "the same after reopen"
            } else {
                "changed by the reopen"
            }
        ));
    }

    // Disconnected, a stale edit refused, the disconnection undone as a new revision.
    let revision = doc.revision();
    let mut undone = false;
    match doc.edit(revision, |d| {
        d.disconnect(pin);
        Ok(())
    }) {
        Ok(previous) => {
            let gone = net_name(doc.design(), doc.design().select(pin).and_then(|s| s.net));
            let stale = doc.edit(revision, |d| d.connect(pin, 4)).is_err();
            let next = doc.revision();
            let restored = doc
                .edit(next, |d| {
                    *d = previous;
                    Ok(())
                })
                .is_ok();
            let again = net_name(doc.design(), doc.design().select(pin).and_then(|s| s.net));
            undone = gone == "no net" && stale && restored && again == "TIMER";
            out.push(format!(
                "Disconnected U1 pin 4: {gone} · an edit on revision {revision} {} · undone: {again} (revision {})",
                if stale { "refused as stale" } else { "accepted" },
                doc.revision()
            ));
        }
        Err(e) => out.push(format!("Disconnecting U1 pin 4 was refused: {e}")),
    }

    let status = if graph && crossings > 0 && followed && undone {
        format!(
            "Named nets: the saved graph equals the independent circuit, {crossings} crossing without a junction joins nothing, U1 pin 4 is followed through the reopen and its disconnection undone"
        )
    } else {
        "Named nets: outside its checks (see the lines)".to_string()
    };
    (status, out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Named nets: the saved graph equals"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
