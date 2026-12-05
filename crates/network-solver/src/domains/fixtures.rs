//! B54 fixtures use the across/through convention of M6. The solver's voltage
//! slot carries the across quantity and its branch-current slot carries flow.
use crate::{Element, Error, Group, Model, groups};

#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub quantity: &'static str,
    pub unit: &'static str,
    pub actual: f64,
    pub reference: f64,
    pub tolerance: f64,
}

impl Reading {
    pub fn within_tolerance(&self) -> bool {
        (self.actual - self.reference).abs() <= self.tolerance
    }
}

pub type Sample = fn(u64) -> Result<Vec<Reading>, Error>;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn capacity(id: u64, node: u64, capacity: f64, initial: f64) -> Element {
    element(
        id,
        node,
        0,
        Model::Capacitor {
            farads: capacity,
            initial_volts: initial,
        },
    )
}

fn resistance(id: u64, a: u64, b: u64, resistance: f64) -> Element {
    element(id, a, b, Model::Resistor { ohms: resistance })
}

fn run(elements: &[Element], ns: u64) -> Result<Group, Error> {
    let mut group = groups(75, 1, elements, &[0])?
        .pop()
        .ok_or(Error::UnknownPort)?;
    group.advance_to(ns)?;
    Ok(group)
}

fn reading(
    quantity: &'static str,
    unit: &'static str,
    actual: f64,
    reference: f64,
    tolerance: f64,
) -> Reading {
    Reading {
        quantity,
        unit,
        actual,
        reference,
        tolerance,
    }
}

fn source() -> Element {
    element(1, 1, 0, Model::Voltage { volts: 5.0 })
}

pub fn divider(ns: u64) -> Result<Vec<Reading>, Error> {
    let group = run(
        &[
            source(),
            resistance(2, 1, 2, 1000.),
            resistance(3, 2, 0, 1000.),
        ],
        ns,
    )?;
    Ok(vec![
        reading("Output voltage", "V", group.volts(2)?, 2.5, 1e-10),
        reading(
            "Supply current into positive terminal",
            "A",
            group.amps(1)?,
            -0.0025,
            1e-12,
        ),
    ])
}

pub fn rc(ns: u64) -> Result<Vec<Reading>, Error> {
    let group = run(
        &[
            source(),
            resistance(2, 1, 2, 1000.),
            capacity(3, 2, 1e-6, 0.),
        ],
        ns,
    )?;
    let expected = 5. * (1. - (-(ns as f64) / 1e6).exp());
    Ok(vec![reading(
        "Capacitor voltage",
        "V",
        group.volts(2)?,
        expected,
        0.0005,
    )])
}

/// m=1 kg, b=4 N s/m, k=4 N/m, x(0)=1 m, v(0)=0.
/// Force balance in the mobility analogy uses parallel branches for m, b and k.
pub fn spring(ns: u64) -> Result<Vec<Reading>, Error> {
    let g = run(
        &[
            capacity(1, 1, 1., 0.),
            resistance(2, 1, 0, 0.25),
            element(
                3,
                1,
                0,
                Model::Inductor {
                    henries: 0.25,
                    initial_amps: 4.,
                },
            ),
        ],
        ns,
    )?;
    let t = ns as f64 * 1e-9;
    let decay = (-2. * t).exp();
    Ok(vec![
        reading(
            "Position",
            "m",
            g.amps(3)? / 4.,
            (1. + 2. * t) * decay,
            0.0005,
        ),
        reading("Velocity", "m/s", g.volts(1)?, -4. * t * decay, 0.0005),
    ])
}

/// Equal tanks with hydraulic capacitance 0.001 m³/Pa connected through
/// 2000 Pa s/m³. Pressure difference decays with time constant R*C/2 = 1 s.
pub fn tanks(ns: u64) -> Result<Vec<Reading>, Error> {
    let g = run(
        &[
            capacity(1, 1, 0.001, 2000.),
            capacity(2, 2, 0.001, 0.),
            resistance(3, 1, 2, 2000.),
        ],
        ns,
    )?;
    let decay = (-(ns as f64) * 1e-9).exp();
    Ok(vec![
        reading(
            "Tank A gauge pressure",
            "Pa",
            g.volts(1)?,
            1000. * (1. + decay),
            0.3,
        ),
        reading(
            "Tank B gauge pressure",
            "Pa",
            g.volts(2)?,
            1000. * (1. - decay),
            0.3,
        ),
        reading("Pipe flow from A to B", "m³/s", g.amps(3)?, decay, 0.0003),
    ])
}

pub fn stock(ns: u64) -> Result<Vec<Reading>, Error> {
    let g = run(
        &[
            capacity(1, 1, 1., 3.),
            element(2, 0, 1, Model::Current { amps: 2. }),
        ],
        ns,
    )?;
    Ok(vec![reading(
        "Stock",
        "kg",
        g.volts(1)?,
        3. + 2. * ns as f64 * 1e-9,
        1e-9,
    )])
}

// These two B54 reference networks do not register motor or thermal providers.
pub fn cooling(ns: u64) -> Result<Vec<Reading>, Error> {
    let g = run(&[capacity(1, 1, 2., 40.), resistance(2, 1, 0, 1.)], ns)?;
    let expected = 293.15 + 40. * (-(ns as f64) * 0.5e-9).exp();
    Ok(vec![reading(
        "Mass temperature",
        "K",
        293.15 + g.volts(1)?,
        expected,
        0.005,
    )])
}

pub fn flywheel(ns: u64) -> Result<Vec<Reading>, Error> {
    let g = run(&[capacity(1, 1, 2., 10.), resistance(2, 1, 0, 1.)], ns)?;
    Ok(vec![reading(
        "Angular velocity",
        "rad/s",
        g.volts(1)?,
        10. * (-(ns as f64) * 0.5e-9).exp(),
        0.002,
    )])
}
