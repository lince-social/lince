//! B44 sample-and-hold adapter, and the general sampled receiver and driven switch behind it.
//!
//! [`Lamp`] and [`gate_state`] stay as the B44 regression. [`Receiver`] is the same Schmitt
//! behaviour with declared thresholds — high at or above `high_volts`, low at or below
//! `low_volts`, otherwise retain — and [`DrivenSwitch`] drives a real
//! [`lince_network_solver::Model::Switch`] on the next microstep. An unavailable input has no
//! logic level: [`Receiver::unpowered`] says so instead of guessing one.
//! All timing is integer M5 nanoseconds.
use crate::functional::Movement;
use lince_network_solver::{Element, Error, Group, Model, groups};
const SAMPLE: u64 = 1_000_000;

/// Schmitt receiver shared with the Signal domain exhibit.
pub fn gate_state(was_on: bool, volts: f64) -> bool {
    if was_on { volts > 1.5 } else { volts >= 3.0 }
}
/// A sampled receiver with hysteresis. The thresholds and the initial state are declared, not
/// inferred, and a sample between them retains the previous state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Receiver {
    pub low_volts: f64,
    pub high_volts: f64,
    pub state: bool,
}
impl Receiver {
    /// A receiver starting in `state`. Refused unless `low_volts <= high_volts` and both are
    /// finite: a reversed window would make the result depend on the sampling order.
    pub fn new(low_volts: f64, high_volts: f64, state: bool) -> Result<Self, Error> {
        if !low_volts.is_finite() || !high_volts.is_finite() || low_volts > high_volts {
            return Err(Error::InvalidModel);
        }
        Ok(Self {
            low_volts,
            high_volts,
            state,
        })
    }
    /// The level after sampling `volts`: high at or above `high_volts`, low at or below
    /// `low_volts`, otherwise the state it already held.
    pub fn sample(&mut self, volts: f64) -> bool {
        if volts >= self.high_volts {
            self.state = true;
        } else if volts <= self.low_volts {
            self.state = false;
        }
        self.state
    }
    /// Never infer a valid logic level from an unavailable input: with the controller supply
    /// removed there is no level to report, and this is the declared answer.
    pub fn unpowered(&self) -> Option<bool> {
        None
    }
    /// The level after sampling `volts` while the controller is supplied, or the declared
    /// unpowered state when it is not. An unsupplied sample changes nothing.
    pub fn powered_sample(&mut self, volts: f64, supplied: bool) -> Option<bool> {
        if !supplied {
            return self.unpowered();
        }
        Some(self.sample(volts))
    }
}

/// A switch with a finite on and off resistance, driven by a receiver's level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrivenSwitch {
    pub on_ohms: f64,
    pub off_ohms: f64,
}
impl DrivenSwitch {
    /// The B44 switch: 0.1 Ω closed, 10¹² Ω open.
    pub const B44: DrivenSwitch = DrivenSwitch {
        on_ohms: 0.1,
        off_ohms: 1e12,
    };
    /// The resistance the switch presents in `closed`.
    pub fn ohms(&self, closed: bool) -> f64 {
        if closed { self.on_ohms } else { self.off_ohms }
    }
    pub fn model(&self, closed: bool) -> Model {
        Model::Switch {
            closed,
            on_ohms: self.on_ohms,
            off_ohms: self.off_ohms,
        }
    }
    /// Apply the level to element `id` of `group`. The edit lands on the next microstep: the
    /// level sampled now drives the switch the solver steps into, never the step just solved.
    ///
    /// That is [`Group::edit_next`] and not [`Group::edit`], which would re-solve the present
    /// instant: the level was read off that very step, so changing it would let the sample decide
    /// its own input. Holding it until the next step is what makes this a sample-and-hold.
    pub fn drive(&self, group: &mut Group, id: u64, closed: bool) -> Result<(), Error> {
        group.edit_next(group.revision(), id, self.model(closed))
    }
}

fn switch(closed: bool) -> Model {
    Model::Switch {
        closed,
        on_ohms: 0.1,
        off_ohms: 1e12,
    }
}
fn res(ohms: f64) -> Model {
    Model::Resistor { ohms }
}
fn v(volts: f64) -> Model {
    Model::Voltage { volts }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub ns: u64,
    pub gate_v: f64,
    pub volts: f64,
    pub amps: f64,
    pub watts: f64,
    pub brightness: f64,
    pub available: bool,
}
pub struct Lamp {
    group: Group,
    movement: Movement,
    input: bool,
    driver: bool,
    pub return_closed: bool,
    pub supply_on: bool,
    ohms: f64,
}
impl Lamp {
    pub fn new(writer: u64) -> Result<Self, Error> {
        // Junctions 1 supply, 2 driver, 3 lamp return, 4 held trigger and 5 gate.
        let components = [
            (1, 1, 0, v(5.)),
            (2, 1, 2, switch(false)),
            (3, 2, 3, res(100.)),
            (4, 3, 0, switch(true)),
            (5, 4, 0, v(0.)),
            (6, 4, 5, res(10_000.)),
            (
                7,
                5,
                0,
                Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 0.,
                },
            ),
        ]
        .map(|(id, a, b, model)| Element { id, a, b, model });
        // The RC and lamp have independent graphs except for reference. A high-value
        // input-to-supply bias is the controller input leakage and makes one admitted group.
        let mut components = components.to_vec();
        components.push(Element {
            id: 8,
            a: 4,
            b: 1,
            model: res(1e12),
        });
        let mut g = groups(writer, 1, &components, &[0])?;
        if g.len() != 1 {
            return Err(Error::InvalidModel);
        }
        Ok(Self {
            group: g.remove(0),
            movement: Movement::default(),
            input: false,
            driver: false,
            return_closed: true,
            supply_on: true,
            ohms: 100.,
        })
    }
    fn edit(&mut self, id: u64, model: Model) -> Result<(), Error> {
        self.group.edit(self.group.revision(), id, model)
    }
    pub fn supply(&mut self, on: bool) -> Result<(), Error> {
        self.edit(1, v(if on { 5. } else { 0. }))?;
        self.supply_on = on;
        Ok(())
    }
    pub fn return_path(&mut self, closed: bool) -> Result<(), Error> {
        self.edit(4, switch(closed))?;
        self.return_closed = closed;
        Ok(())
    }
    pub fn load(&mut self, ohms: f64) -> Result<(), Error> {
        if !(10.0..=1000.).contains(&ohms) {
            return Err(Error::InvalidModel);
        }
        self.edit(3, res(ohms))?;
        self.ohms = ohms;
        Ok(())
    }
    pub fn step(&mut self, crossing: bool) -> Result<Reading, Error> {
        let until = self
            .group
            .time_ns()
            .checked_add(SAMPLE)
            .ok_or(Error::ResourceLimit)?;
        // An accepted command at this sample either crosses the sensor slab or remains away.
        let mut movement = self.movement.clone();
        let command = movement
            .sample(
                until,
                if crossing { -0.0005 } else { 2. },
                if crossing { 1. } else { 0. },
            )
            .map_err(|_| Error::InvalidModel)?;
        let held = command && self.supply_on;
        if held != self.input {
            self.edit(5, v(if held { 5. } else { 0. }))?;
            self.input = held;
        }
        self.group.advance_to(until)?;
        self.movement = movement;
        let gate = self.group.volts(5)?;
        let drive = gate_state(self.driver, gate);
        if drive != self.driver {
            self.edit(2, switch(drive))?;
            self.driver = drive
        }
        self.read()
    }
    pub fn read(&self) -> Result<Reading, Error> {
        let volts = self.group.volts(2)? - self.group.volts(3)?;
        let amps = self.group.amps(3)?;
        let watts = volts * amps;
        let brightness = if watts < 1e-9 {
            0.
        } else {
            (watts / 0.25).clamp(0., 1.)
        };
        Ok(Reading {
            ns: self.group.time_ns(),
            gate_v: self.group.volts(5)?,
            volts,
            amps,
            watts,
            brightness,
            available: self.group.volts(1)? >= 4.5 && self.return_closed,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplied_lamp_reacts_to_gate_and_loses_current_on_open_return() {
        let mut l = Lamp::new(1).unwrap();
        assert_eq!(l.read().unwrap().brightness, 0.);
        l.step(true).unwrap();
        for _ in 0..15 {
            l.step(false).unwrap();
        }
        let on = l.read().unwrap();
        assert!(on.brightness > 0.98);
        assert!((on.amps - 5. / 100.2).abs() < 1e-7);
        l.return_path(false).unwrap();
        assert_eq!(l.read().unwrap().brightness, 0.);
        assert!(!l.read().unwrap().available);
    }
}
