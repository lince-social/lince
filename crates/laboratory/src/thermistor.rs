pub const METHOD: &str = "study.thermistor/1";
use crate::study_input::*;
use lince_network_solver::{
    Element, Error, Model,
    coupled::{Coupling, Law},
    groups,
};
fn sweep(
    voltage: f64,
    ohms: f64,
    alpha: f64,
    time: f64,
    steps: u32,
) -> Result<(f64, f64, f64, u64, f64), Error> {
    // The thermal across variable is T minus ambient [K]. Thermal R = 2 K/W, C = 1 J/K.
    let elements = [
        Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Voltage { volts: voltage },
        },
        Element {
            id: 2,
            a: 2,
            b: 0,
            model: Model::Capacitor {
                farads: 1.,
                initial_volts: 0.,
            },
        },
        Element {
            id: 3,
            a: 2,
            b: 0,
            model: Model::Resistor { ohms: 2. },
        },
    ];
    let mut group = groups(44, 1, &elements, &[0])?
        .pop()
        .ok_or(Error::InvalidModel)?;
    let law = Coupling {
        driver: 1,
        receiver: 2,
        law: Law::Joule { ohms, alpha },
    };
    group.set_couplings(group.revision(), &[law])?;
    let start = group.get_state();
    let failed = Coupling {
        law: Law::Joule { ohms: -1., alpha },
        ..law
    };
    if group.set_couplings(group.revision(), &[failed]).is_ok() || group.get_state() != start {
        return Err(Error::IncompatibleState);
    }
    let mut rise = group.volts(2)?;
    let mut heat_loss = 0.;
    let mut supplied = 0.;
    let mut power = -voltage * group.amps(1)?;
    let mut clock = 0;
    let mut work = 0;
    for i in 1..=steps {
        let target = (time * 1e9 * i as f64 / steps as f64).round() as u64;
        let dt = (target - clock) as f64 * 1e-9;
        work += group.advance_to(target)?.steps;
        let next = group.volts(2)?;
        let next_power = -group.volts(1)? * group.amps(1)?;
        heat_loss += 0.25 * (rise + next) * dt;
        supplied += 0.5 * (power + next_power) * dt;
        clock = target;
        rise = next;
        power = next_power;
    }
    Ok((
        rise,
        supplied,
        heat_loss,
        work,
        group.dc_across(2)?.ok_or(Error::NonConverged)?,
    ))
}
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(
        bytes,
        b"B44 teaching load in the one-node stage 148 thermal ladder",
    )?;
    let [v, r, alpha, t, n] = fields(p)?;
    let v = number(&v, "voltage", 0.0..=5.)?;
    let r = number(&r, "resistance", 5.0..=100.)?;
    let alpha = number(&alpha, "coefficient", 0.0..=0.01)?;
    let t = number(&t, "time s", 0.001..=40.)?;
    let n = integer(&n, "steps", 16..=512)?;
    let one = sweep(v, r, 0., t, n).map_err(|e| format!("M6 one-way: {e:?}"))?;
    let (rise, input, loss, steps, dc) =
        sweep(v, r, alpha, t, n).map_err(|e| format!("M6 feedback: {e:?}"))?;
    let eq = 4. * v * v / r / (1. + (1. + 8. * alpha * v * v / r).sqrt());
    let exact = 2. * v * v / r * (-(-t / 2.).exp_m1());
    // The root comparison is absolute near zero. The energy check is a
    // quadrature target relative to the energy supplied over this run.
    let root = comparison("Steady rise", dc - eq, 1e-6, "K");
    let energy = comparison(
        "Energy balance (1% of input, 1 nJ floor)",
        input - rise - loss,
        (0.01 * input.abs()).max(1e-9),
        "J",
    );
    Ok(format!("Shared M6 group · one thermal capacity · 293.15 K ambient\nOne-way rise {:.8} K · analytic {exact:.8} K · feedback rise {rise:.8} K\nSolved steady rise {dc:.8} K · quadratic reference {eq:.8} K · terminal I {:.8} A\nElectrical {input:.8} J · stored {rise:.8} J · ambient {loss:.8} J · balance {:.3e} J ({n} quadrature intervals)\n{steps} accepted solver steps · invalid coupled revision rolled back\nB44 · 0–5 V · 5–100 Ω · α 0–0.01/K · 0.001–40 s · 16–512 steps\n{root}\n{energy}",one.0,v/(r*(1.+alpha*rise)),input-rise-loss).into_bytes())
}
