//! The Laboratory's fault bench (Workspace stage 118): circuit faults diagnosed on the native
//! network solver (`lince-network-instruments`, its `diagnosis` and `watch` modules), on the
//! event kernel's one clock.
//!
//! Two small diagnoses first: two ideal supplies on one net (a wiring finding, then the solver's
//! singular matrix linked to the same terminals) and a transistor the native solver has no model
//! for. Then a fused load: a 5 V supply, a 1 Ω fuse rated 10 mA for 1 ms whose defined damage
//! state is "blown" (an imposed failure rule), a 1 kΩ load as the return and a 200 Ω bypass switch
//! across it. The return is removed and restored; the bypass overloads the fuse for 600 µs (no
//! fault) and then for longer than the dwell (the fault at exactly 4 ms, the run paused on the
//! damage); a checkpoint from before the fault is restored and the fault comes again; then a power
//! cycle, a restart and a reset each show their declared effect. The panel's lines are the
//! findings with their terminals, limits and damage state.

use lince_kernel::Stepping;
use lince_network_instruments::diagnosis::{duration, si};
use lince_network_instruments::solver::Model;
use lince_network_instruments::{
    Circuit, Class, Damage, Finding, Kind, Part, PartModel, Policy, Rated, Rating, Watch, diagnose,
};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Fault bench";

const SUPPLY: u64 = 0;
const FUSE: u64 = 1;
const LOAD: u64 = 2;
const BYPASS: u64 = 3;
const FUSE_AMPS: f64 = 0.010;
const DWELL: u64 = 1_000_000;
const OFF_OHMS: f64 = 1e9;
const CHECK_NS: u64 = 10_000;

fn circuit(parts: Vec<Part>) -> Circuit {
    Circuit {
        authority: 118,
        parts,
        references: vec![0],
    }
}

fn supply(volts: f64) -> Part {
    Part::native(SUPPLY, "Supply", 1, 0, Model::Voltage { volts })
}

fn resistor(id: u64, name: &str, a: u64, b: u64, ohms: f64) -> Part {
    Part::native(id, name, a, b, Model::Resistor { ohms })
}

fn fuse_model(closed: bool) -> Model {
    Model::Switch {
        closed,
        on_ohms: 1.,
        off_ohms: OFF_OHMS,
    }
}

fn bypass_model(closed: bool) -> Model {
    Model::Switch {
        closed,
        on_ohms: 200.,
        off_ohms: OFF_OHMS,
    }
}

fn fused() -> Circuit {
    let fuse = Part::native(FUSE, "Fuse", 1, 2, fuse_model(true)).rated(Rating {
        rated: Rated::Current,
        limit: FUSE_AMPS,
        dwell_ns: DWELL,
        damage: Some(Damage {
            name: "blown".to_string(),
            model: fuse_model(false),
            imposed: true,
        }),
    });
    circuit(vec![
        supply(5.),
        fuse,
        resistor(LOAD, "Load", 2, 0, 1000.),
        Part::native(BYPASS, "Bypass", 2, 0, bypass_model(false)),
    ])
}

fn parallel(a: f64, b: f64) -> f64 {
    a * b / (a + b)
}

/// The fuse current with the bypass open, closed, and closed with the fuse blown.
fn normal() -> f64 {
    5. / (1. + parallel(1000., OFF_OHMS))
}
fn overload() -> f64 {
    5. / (1. + parallel(1000., 200.))
}
fn blown() -> f64 {
    5. / (OFF_OHMS + parallel(1000., 200.))
}

/// "Wiring · open loop · Supply has no return… · terminals …".
fn said(f: &Finding, c: &Circuit) -> String {
    let links = f.links(c);
    if links.is_empty() {
        format!("{} · {} · {}", f.class().name(), f.kind.title(), f.text)
    } else {
        format!(
            "{} · {} · {} · {links}",
            f.class().name(),
            f.kind.title(),
            f.text
        )
    }
}

fn fuse_amps(w: &Watch) -> Option<f64> {
    w.reading(FUSE).and_then(|r| r.amps.valid())
}

fn amps_text(w: &Watch) -> String {
    fuse_amps(w).map_or_else(|| "unavailable".to_string(), |a| si(a, "A"))
}

fn near(w: &Watch, expected: f64, tolerance: f64) -> bool {
    fuse_amps(w).is_some_and(|a| (a - expected).abs() <= tolerance)
}

fn rating_times(f: &Finding) -> Option<(u64, Option<u64>, Option<u64>)> {
    match f.kind {
        Kind::RatingExceeded {
            onset_ns,
            cleared_ns,
            fault_ns,
            ..
        } => Some((onset_ns, cleared_ns, fault_ns)),
        _ => None,
    }
}

/// "Fault bench": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let mut outside: Vec<&str> = Vec::new();

    // Two small diagnoses: a wiring fault the solver then fails on, and an unsupported model.
    let shorted = circuit(vec![
        supply(5.),
        Part::native(1, "Second supply", 1, 0, Model::Voltage { volts: 3. }),
        resistor(2, "R", 1, 0, 1000.),
    ]);
    let found = diagnose(&shorted);
    let classes: Vec<Class> = found.iter().map(Finding::class).collect();
    if classes != [Class::Wiring, Class::Solver] {
        outside.push("the shorted supplies");
    }
    for f in &found {
        out.push(format!("Two supplies on one net · {}", said(f, &shorted)));
    }
    let transistor = circuit(vec![
        supply(5.),
        resistor(1, "R", 1, 2, 1000.),
        Part::other(2, "Q1", 2, 0, "NPN transistor"),
    ]);
    let found = diagnose(&transistor);
    if found.iter().map(Finding::class).collect::<Vec<_>>() != [Class::Model] {
        outside.push("the transistor");
    }
    for f in &found {
        out.push(format!("A transistor · {}", said(f, &transistor)));
    }

    out.push(
        "Fused load · 5 V supply, 1 Ω fuse rated 10 mA for 1 ms (damage state \"blown\", an \
         imposed failure rule), 1 kΩ load, 200 Ω bypass switch"
            .to_string(),
    );
    let policy = Policy {
        check_ns: CHECK_NS,
        pause_on: vec![Class::Damage],
    };
    let mut w = Watch::new("Fused load", fused(), policy);

    // Remove the return, then restore it.
    let Ok(load) = w.remove(LOAD) else {
        return (format!("{BENCH}: the load could not be removed"), out);
    };
    if w.design()
        .iter()
        .map(|f| f.kind.clone())
        .collect::<Vec<_>>()
        != [Kind::OpenLoop]
    {
        outside.push("the removed return");
    }
    for f in w.design() {
        out.push(format!("Return removed · {}", said(f, w.circuit())));
    }
    out.push(format!("Return removed · fuse {}", amps_text(&w)));
    if w.insert(load).is_err() || !w.design().is_empty() || !near(&w, normal(), 1e-9) {
        outside.push("the restored return");
    }
    out.push(format!(
        "Return restored · no findings · fuse {}",
        amps_text(&w)
    ));

    // A short overload, then one longer than the dwell.
    let bypass = |closed| PartModel::Native(bypass_model(closed));
    w.advance_to(1_000_000);
    let _ = w.edit(BYPASS, bypass(true));
    w.advance_to(1_600_000);
    let _ = w.edit(BYPASS, bypass(false));
    if w.log().first().and_then(rating_times) != Some((1_000_000, Some(1_600_000), None)) {
        outside.push("the short overload");
    }
    if let Some(f) = w.log().first() {
        out.push(format!(
            "Bypass closed 1.000 ms to 1.600 ms · {}",
            said(f, w.circuit())
        ));
    }
    w.advance_to(3_000_000);
    let _ = w.edit(BYPASS, bypass(true));
    w.advance_to(3_500_000);
    let checkpoint = w.checkpoint();
    w.advance_to(10_000_000);
    let fault = w.log().get(1).and_then(rating_times).and_then(|t| t.2);
    if fault != Some(4_000_000)
        || w.paused().map(|f| f.kind.clone()) != Some(Kind::Damaged)
        || !near(&w, blown(), 1e-12)
    {
        outside.push("the fault");
    }
    for f in w.log().iter().skip(1) {
        out.push(format!(
            "Bypass closed at 3.000 ms · {}",
            said(f, w.circuit())
        ));
    }
    let paused_on = w
        .paused()
        .map_or("nothing", |f| f.class().name())
        .to_string();
    out.push(format!(
        "Paused at {} on {paused_on} · fuse {}",
        duration(w.now()),
        amps_text(&w)
    ));
    let paused = w.state_hash();

    // Restore the checkpoint: the fault comes again at the same time with the same state.
    let again = w.restore(&checkpoint).is_ok() && w.damaged(FUSE).is_none() && {
        w.advance_to(10_000_000);
        w.now() == 4_000_000 && w.state_hash() == paused
    };
    if !again {
        outside.push("the restored checkpoint");
    }
    out.push(format!(
        "Checkpoint at {} restored · the fuse whole again; the fault again at {}{}",
        duration(checkpoint.time_ns()),
        duration(w.now()),
        if again { " with the same state" } else { "" }
    ));

    // Power cycle: the fuse stays blown.
    w.resume();
    w.power_cycle(500_000);
    let off = !w.powered();
    w.advance_to(4_500_000);
    let cycled = off && w.powered() && w.damaged(FUSE).is_some() && near(&w, blown(), 1e-12);
    if !cycled {
        outside.push("the power cycle");
    }
    out.push(format!(
        "Power cycle, 500 µs off · the fuse stays blown · fuse {}",
        amps_text(&w)
    ));

    // Restart: a new run; the fuse stays blown.
    w.restart();
    if w.now() != 0 || !w.log().is_empty() || w.damaged(FUSE).is_none() {
        outside.push("the restart");
    }
    out.push(format!(
        "Restart · time 0, the run's findings cleared, the fuse stays blown · fuse {}",
        amps_text(&w)
    ));

    // Reset with the bypass still closed: it blows again one dwell later.
    w.reset();
    let whole = w.damaged(FUSE).is_none() && near(&w, overload(), 1e-9);
    w.advance_to(10_000_000);
    if !whole || w.now() != DWELL || w.paused().is_none() {
        outside.push("the reset under overload");
    }
    out.push(format!(
        "Reset with the bypass still closed · the fuse whole, the overload back; blown again at {}",
        duration(w.now())
    ));

    // Repair the source of the fault, then reset.
    w.resume();
    let _ = w.edit(BYPASS, bypass(false));
    w.reset();
    if w.faulted() || !near(&w, normal(), 1e-9) || w.next_due().is_some() {
        outside.push("the repair");
    }
    out.push(format!(
        "Bypass opened and reset · fuse {}, nothing latched, nothing due",
        amps_text(&w)
    ));
    let _ = w.advance_to(w.now() + 60_000_000_000);

    let verdict = if outside.is_empty() {
        "reset, power cycle and restart as declared".to_string()
    } else {
        format!("outside the declaration at {}", outside.join(", "))
    };
    let status = match fault {
        Some(t) => format!(
            "{BENCH}: wiring, model, solver and rating faults told apart; the fuse blew at {} \
             after {} above {}; {verdict}",
            duration(t),
            duration(DWELL),
            si(FUSE_AMPS, "A")
        ),
        None => format!("{BENCH}: the fuse never blew; {verdict}"),
    };
    (status, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_tells_the_faults_apart_and_resets_as_declared() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Fault bench: wiring, model, solver and rating faults told apart; the fuse blew at \
             4.000 ms after 1.000 ms above 10.000 mA; reset, power cycle and restart as declared"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Return removed · Wiring · open loop · ")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Two supplies on one net · Solver · solver failure · ")),
            "{lines:?}"
        );
        assert!(lines.contains(&"Paused at 4.000 ms on Damage · fuse 5.000 nA".to_string()));
        assert!(lines.contains(&"Return restored · no findings · fuse 4.995 mA".to_string()));
    }
}
