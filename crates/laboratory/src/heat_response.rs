pub const METHOD: &str = "study.heat_response/1";
use crate::study_input::*;
use lince_network_solver::{
    Element, Model,
    coupled::{Coupling, Law},
    groups,
};
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(
        bytes,
        b"Normalized stable thermal-response fixture revision 1",
    )?;
    let [power, time, steps] = fields(p)?;
    let target = number(&power, "source power W", 0.0..=10.)?;
    let time = number(&time, "time s", 0.01..=30.)?;
    let steps = integer(&steps, "output intervals", 8..=1024)?;
    // One stable source-driven prompt mode, dP/dt = (Pset-P)/1 s. Thermal row
    // C*dT/dt=P-G*T, with C=2 J/K and G=1 W/K. Both rows have one M6 time.
    let branch = |id, a, model| Element { id, a, b: 0, model };
    let es = [
        branch(
            1,
            1,
            Model::Capacitor {
                farads: 1.,
                initial_volts: 0.,
            },
        ),
        branch(2, 1, Model::Resistor { ohms: 1. }),
        branch(3, 1, Model::Current { amps: -target }),
        branch(
            4,
            2,
            Model::Capacitor {
                farads: 2.,
                initial_volts: 0.,
            },
        ),
        branch(5, 2, Model::Resistor { ohms: 1. }),
    ];
    let err = |e| format!("M6: {e:?}");
    let mut g = groups(174, 1, &es, &[0])
        .map_err(err)?
        .pop()
        .ok_or("missing group")?;
    g.set_couplings(
        g.revision(),
        &[Coupling {
            driver: 1,
            receiver: 2,
            law: Law::Transfer { gain: 1. },
        }],
    )
    .map_err(err)?;
    let mut old = (0., 0.);
    let mut incoming = 0.;
    let mut outgoing = 0.;
    let mut tick = 0;
    for i in 1..=steps {
        let now = (time * 1e9 * i as f64 / steps as f64).round() as u64;
        g.advance_to(now).map_err(err)?;
        let dt = (now - tick) as f64 * 1e-9;
        let next = (g.volts(1).map_err(err)?, g.volts(2).map_err(err)?);
        incoming += 0.5 * (old.0 + next.0) * dt;
        outgoing += 0.5 * (old.1 + next.1) * dt;
        tick = now;
        old = next;
    }
    let checkpoint = g.get_state();
    if g.set_couplings(
        g.revision(),
        &[Coupling {
            driver: 1,
            receiver: 99,
            law: Law::Transfer { gain: 1. },
        }],
    )
    .is_ok()
        || g.get_state() != checkpoint
    {
        return Err("coupled rollback failed".into());
    }
    let p_ref = target * (-(-time).exp_m1());
    let t_ref = target * (-(-time / 2.).exp_m1()).powi(2);
    Ok(format!("Normalized civilian point-kinetics heat benchmark · both rows at {tick} ns\nPower {:.8} W (analytic {p_ref:.8}) · rise {:.8} K (analytic {t_ref:.8})\nDeposited {incoming:.8} J · stored {:.8} J · lost {outgoing:.8} J · quadrature balance {:.3e} J\nRejected invalid coupling preserved both states. Single stable synthetic mode and constant heat capacity.",old.0,old.1,2.*old.1,incoming-2.*old.1-outgoing).into_bytes())
}
