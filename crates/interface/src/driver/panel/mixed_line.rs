//! Stage 120: analog and digital parts on one clock, the `lince-mixed-signal` evaluator's
//! replay fixture shown with its independent references. An open-drain driver releases a line
//! held by a 1 kΩ pull-up at 5 V; two push-pull drivers contend; a discharged 1 µF line rises
//! through the pull-up to the receiver's 2.5 V threshold, where two drain commands arrive at the
//! same instant: the crossing and the edges keep one order, also when replayed from a snapshot.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_kernel::{Stepping, Value, What};
use lince_mixed_signal::{
    BusModel, Circuit, Driver, Logic, OutputStage, Strength,
    dialect::{EVALUATOR, NATIVE_DIALECT},
};
use lince_network_solver::{Element, Model};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct Bench {
    lines: Vec<String>,
}

fn model(drivers: Vec<Driver>, pullup: bool, cap: bool) -> BusModel {
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 5.0 },
    }];
    if pullup {
        elements.push(Element {
            id: 2,
            a: 1,
            b: 2,
            model: Model::Resistor { ohms: 1000.0 },
        });
    }
    if cap {
        elements.push(Element {
            id: 3,
            a: 2,
            b: 0,
            model: Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.0,
            },
        });
    }
    BusModel {
        authority: 120,
        revision: 1,
        elements,
        reference: 0,
        supply: 1,
        line: 2,
        low_volts: 1.5,
        high_volts: 2.5,
        drivers,
    }
}

fn driver(source: u32, stage: OutputStage, initial: Logic) -> Driver {
    Driver {
        source,
        stage,
        strength: Strength::Strong,
        on_ohms: 10.0,
        off_ohms: 1e12,
        initial,
    }
}

fn level(l: Logic) -> &'static str {
    match l {
        Logic::Low => "0",
        Logic::High => "1",
        Logic::X => "X",
        Logic::Z => "Z",
    }
}

fn value(v: Value) -> &'static str {
    match v {
        Value::Int(0) => "0",
        Value::Int(1) => "1",
        Value::Int(2) => "X",
        Value::Int(3) => "Z",
        _ => "?",
    }
}

fn circuit(m: BusModel) -> Result<Circuit, String> {
    Circuit::new(EVALUATOR, NATIVE_DIALECT, m).map_err(|e| format!("{e:?}"))
}

/// The inputs a circuit's trace holds, in its order.
fn order(c: &Circuit) -> Vec<String> {
    c.trace()
        .iter()
        .filter_map(|e| match e.what {
            What::Input { value: v, .. } => Some(format!(
                "{} → {} (microstep {}, source {})",
                if e.stamp.source == 0 {
                    "receiver".to_owned()
                } else {
                    format!("drain {}", e.stamp.source)
                },
                value(v),
                e.stamp.micro,
                e.stamp.source
            )),
            _ => None,
        })
        .collect()
}

fn run() -> Result<Vec<String>, String> {
    let err = |e| format!("{e:?}");
    let mut out = Vec::new();

    let mut c = circuit(model(
        vec![driver(12, OutputStage::OpenDrain, Logic::X)],
        true,
        false,
    ))?;
    out.push(format!(
        "Open drain, 10 Ω into a 1 kΩ pull-up at 5 V · commanded X: line {} · receiver {}",
        level(c.resolved()),
        level(c.receiver())
    ));
    for (t, command, reference) in [
        (1_000u64, Logic::Low, 5.0 * 10.0 / 1010.0),
        (2_000, Logic::High, 5.0),
        (3_000, Logic::Z, 5.0),
    ] {
        c.schedule(t, 12, command).map_err(err)?;
        let _ = c.advance_to(t);
        out.push(format!(
            "Drive {} at {t} ns: line {} · receiver {} · {:.6} V (reference {reference:.6} V)",
            level(command),
            level(c.resolved()),
            level(c.receiver()),
            c.voltage().map_err(err)?
        ));
    }

    let low = driver(8, OutputStage::PushPull, Logic::Low);
    let mut high = driver(2, OutputStage::PushPull, Logic::High);
    let c = circuit(model(vec![low.clone(), high.clone()], false, false))?;
    out.push(format!(
        "Two 10 Ω push-pull drivers, 0 against 1: line {} · receiver {} · {:.6} V (reference 2.500000 V)",
        level(c.resolved()),
        level(c.receiver()),
        c.voltage().map_err(err)?
    ));
    high.strength = Strength::Weak;
    high.on_ohms = 1000.0;
    let c = circuit(model(vec![low, high], false, false))?;
    out.push(format!(
        "A weak 1 kΩ 1 against a strong 0: line {} · {:.6} V (reference {:.6} V)",
        level(c.resolved()),
        c.voltage().map_err(err)?,
        5.0 * 10.0 / 1010.0
    ));

    let mut c = circuit(model(
        vec![
            driver(10, OutputStage::OpenDrain, Logic::Z),
            driver(3, OutputStage::OpenDrain, Logic::Z),
        ],
        true,
        true,
    ))?;
    let crossing = c.next_due().ok_or("no threshold crossing is due")?;
    out.push(format!(
        "A discharged 1 µF line through the pull-up reaches 2.5 V at {crossing} ns (reference {:.0} ns, RC·ln 2)",
        1e6 * 2f64.ln()
    ));
    c.schedule(crossing, 10, Logic::Low).map_err(err)?;
    c.schedule(crossing, 3, Logic::Low).map_err(err)?;
    let snapshot = c.get_state();
    let _ = c.advance_to(crossing);
    let first = order(&c);
    let hash = c.state_hash();
    out.push(format!(
        "Drains 10 and 3 commanded 0 at the crossing: {} · line {} · receiver {}",
        first.join(" · "),
        level(c.resolved()),
        level(c.receiver())
    ));
    let v0 = c.voltage().map_err(err)?;
    c.set_state(&snapshot).map_err(|e| format!("{e:?}"))?;
    let _ = c.advance_to(crossing);
    out.push(
        if order(&c) == first && c.state_hash() == hash {
            "Replayed from the snapshot: the same order and the same state"
        } else {
            "Replayed from the snapshot: the order or the state differs"
        }
        .to_owned(),
    );
    // Closed-form discharge into the two parallel 10 Ω drains against the pull-up, down to the
    // receiver's lower threshold (1.5 V).
    let final_v = 5.0 * 5.0 / 1005.0;
    let tau_ns = 1e3 * 1000.0 * 5.0 / 1005.0;
    let expected = tau_ns * ((v0 - final_v) / (1.5 - final_v)).ln();
    let fall = c.next_due().ok_or("no falling crossing is due")?;
    let _ = c.advance_to(fall);
    out.push(format!(
        "The receiver reads {} {} ns after the crossing (reference {expected:.0} ns)",
        level(c.receiver()),
        fall - crossing
    ));
    Ok(out)
}

pub(super) fn show(
    w: &mut World,
    parent: NodeIdx,
    bench: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    look::label(w, parent, look::TITLE, look::INK, "Mixed-signal line");
    for line in &bench.borrow().lines {
        look::paragraph(w, parent, look::BODY, look::INK, line);
    }
    let b = bench.clone();
    look::button(w, parent, "Run the mixed-signal line", move |w| {
        let lines = run().unwrap_or_else(|e| vec![format!("The line did not run: {e}")]);
        b.borrow_mut().lines = lines;
        let next = w.get(revision) + 1;
        w.set(revision, next);
    });
}
