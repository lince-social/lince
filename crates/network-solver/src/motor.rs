//! A reciprocal brushed winding and one rigid shaft on the same M6 timebase.
//!
//! [`Drive`] generalizes the fixed connections below to a selected winding, supply path and
//! shaft boundary. Its steady realization puts `I = (V_terminal − EMF) / R_winding` **into the
//! same electrical group as the supply path** — the winding resistance in series with the
//! opposing back EMF — so the rail and the load settle together in one solve. The terminal
//! voltage is never sent to a separate activity that feeds current straight back: that
//! instantaneous directed loop is refused by [`Coupling::admit`], because a hidden one-tick
//! delay would change the experiment. Each loss is reported once, at its own [`Location`].
pub mod powered;
pub mod reference;
use crate::{Element, ElementId, Error, Group, Model, Node, groups};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
pub struct Motor {
    pub ohms: f64,
    pub henries: f64,
    pub newton_metres_per_amp: f64,
    pub rotor_kg_m2: f64,
    pub load_kg_m2: f64,
    pub viscous_nm_s: f64,
}
impl Default for Motor {
    fn default() -> Self {
        Self {
            ohms: 2.,
            henries: 0.04,
            newton_metres_per_amp: 0.1,
            rotor_kg_m2: 0.001,
            load_kg_m2: 0.002,
            viscous_nm_s: 0.002,
        }
    }
}
pub struct Shaft {
    group: Group,
    model: Motor,
    volts: f64,
    locked: bool,
}
#[derive(Debug)]
pub struct Exchange {
    pub end_ns: u64,
    pub amps: f64,
    pub radians_per_s: f64,
    pub torque_nm: f64,
    pub back_emf_v: f64,
    /// Net impulse for the rigid load, after its external opposing torque.
    pub load_impulse_nm_s: f64,
    pub supply_j: f64,
    pub losses_j: f64,
    pub load_work_j: f64,
    pub storage_change_j: f64,
}
impl Motor {
    pub fn connect(self, volts: f64, locked: bool) -> Result<Shaft, Error> {
        let k = self.newton_metres_per_amp;
        let inertia = self.rotor_kg_m2 + self.load_kg_m2;
        if !volts.is_finite()
            || [
                self.ohms,
                self.henries,
                k,
                self.rotor_kg_m2,
                self.load_kg_m2,
                self.viscous_nm_s,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err(Error::InvalidModel);
        }
        let element = |id, a, b, model| Element { id, a, b, model };
        let mut parts = vec![
            element(1, 1, 0, Model::Voltage { volts }),
            element(2, 1, 2, Model::Resistor { ohms: self.ohms }),
            element(
                3,
                2,
                if locked { 0 } else { 3 },
                Model::Inductor {
                    henries: self.henries,
                    initial_amps: 0.,
                },
            ),
        ];
        if !locked {
            parts.extend([
                element(
                    4,
                    3,
                    0,
                    Model::Capacitor {
                        farads: inertia / (k * k),
                        initial_volts: 0.,
                    },
                ),
                element(
                    5,
                    3,
                    0,
                    Model::Resistor {
                        ohms: k * k / self.viscous_nm_s,
                    },
                ),
                element(6, 3, 0, Model::Current { amps: 0. }),
            ]);
        }
        let group = groups(1, 1, &parts, &[0])?
            .pop()
            .ok_or(Error::InvalidModel)?;
        Ok(Shaft {
            group,
            model: self,
            volts,
            locked,
        })
    }
}
impl Shaft {
    /// Set the mean armature voltage for the next mechanical interval. Editing
    /// the source leaves inductor current and angular velocity continuous.
    pub fn set_drive(&mut self, volts: f64) -> Result<(), Error> {
        if !volts.is_finite() {
            return Err(Error::InvalidModel);
        }
        if volts != self.volts {
            self.group
                .edit(self.group.revision(), 1, Model::Voltage { volts })?;
            self.volts = volts;
        }
        Ok(())
    }
    pub fn solve_size(&self) -> (usize, usize) {
        (self.group.unknowns(), self.group.retained_bytes())
    }

    fn speed(&self) -> Result<f64, Error> {
        if self.locked {
            Ok(0.)
        } else {
            Ok(self.group.volts(3)? / self.model.newton_metres_per_amp)
        }
    }
    pub fn advance(&mut self, end_ns: u64, opposing_nm: f64) -> Result<Exchange, Error> {
        let start = self.group.time_ns();
        if end_ns <= start {
            return Err(Error::PastTime);
        }
        if !opposing_nm.is_finite() {
            return Err(Error::InvalidModel);
        }
        // Fixed bound on meter samples per exchange. M6 chooses its own adaptive internal steps.
        let before = self.group.get_state();
        let result = self.exchange(start, end_ns, opposing_nm);
        if result.is_err() {
            self.group.set_state(&before)?;
        }
        result
    }
    fn exchange(&mut self, start: u64, end: u64, load: f64) -> Result<Exchange, Error> {
        let m = self.model;
        let k = m.newton_metres_per_amp;
        let w0 = self.speed()?;
        let i0 = self.group.amps(3)?;
        if !self.locked {
            self.group
                .edit(self.group.revision(), 6, Model::Current { amps: load / k })?;
        }
        let (mut i, mut w, mut supply, mut loss, mut work) = (i0, w0, 0., 0., 0.);
        let ticks = end - start;
        let n = ticks.min(8);
        for slot in 1..=n {
            let t = start + (u128::from(ticks) * u128::from(slot) / u128::from(n)) as u64;
            let dt = (t - self.group.time_ns()) as f64 * 1e-9;
            self.group.advance_to(t)?;
            let next_i = self.group.amps(3)?;
            let next_w = self.speed()?;
            supply += self.volts * (i + next_i) * 0.5 * dt;
            loss += (m.ohms * (i * i + next_i * next_i)
                + m.viscous_nm_s * (w * w + next_w * next_w))
                * 0.5
                * dt;
            work += load * (w + next_w) * 0.5 * dt;
            i = next_i;
            w = next_w;
        }
        let storage = 0.5
            * (m.henries * (i * i - i0 * i0) + (m.rotor_kg_m2 + m.load_kg_m2) * (w * w - w0 * w0));
        Ok(Exchange {
            end_ns: end,
            amps: i,
            radians_per_s: w,
            torque_nm: k * i,
            back_emf_v: k * w,
            load_impulse_nm_s: m.load_kg_m2 * (w - w0),
            supply_j: supply,
            losses_j: loss,
            load_work_j: work,
            storage_change_j: storage,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steady_references_and_energy() {
        for step in [5_000_000, 10_000_000, 20_000_000] {
            let m = Motor::default();
            let mut free = m.connect(6., false).unwrap();
            let mut locked = m.connect(6., true).unwrap();
            let mut residual = 0.;
            let mut p = 0.;
            for t in (step..=5_000_000_000u64).step_by(step as usize) {
                let x = free.advance(t, 0.).unwrap();
                p += x.load_impulse_nm_s;
                residual += x.supply_j - x.losses_j - x.storage_change_j;
                assert!((p / m.load_kg_m2 - x.radians_per_s).abs() < 1e-8);
            }
            assert!(residual.abs() < 0.02);
            assert!((free.speed().unwrap() - 0.6 / (0.004 + 0.01)).abs() < 0.01);
            let x = locked.advance(1_000_000_000, 0.).unwrap();
            assert_eq!(x.radians_per_s, 0.);
            assert!((x.amps - 3.).abs() < 1e-4);
            let x = free.advance(5_020_000_000, 0.08).unwrap();
            assert!(x.radians_per_s < 0.6 / 0.014);
        }
    }
}

/// A synthetic DC motor on a speed-controlled test stand, in SI units. Its steady realization
/// lives in the same electrical group as its supply path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    /// Open-circuit supply (V).
    pub supply_volts: f64,
    /// Resistance of the supply and return loop between the source and the motor terminal (Ω).
    pub loop_ohms: f64,
    /// Winding resistance (Ω).
    pub winding_ohms: f64,
    /// Back-EMF constant (V per rad/s).
    pub volts_per_radian_per_s: f64,
    /// Torque constant (N·m per A).
    pub newton_metres_per_amp: f64,
}

impl Default for Drive {
    /// The Record's synthetic drive: a 5 V source, a 0.20 Ω supply and return loop, a 1.80 Ω
    /// winding, 0.020 V per rad/s and 0.020 N·m/A.
    fn default() -> Self {
        Self {
            supply_volts: 5.,
            loop_ohms: 0.20,
            winding_ohms: 1.80,
            volts_per_radian_per_s: 0.020,
            newton_metres_per_amp: 0.020,
        }
    }
}

/// The selected supply path and winding connection: four distinct nets and the four element ids
/// the drive owns, counted up from `first_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wiring {
    /// The source's positive net.
    pub supply: Node,
    /// The motor terminal, after the loop drop. This is the rail an observer reads.
    pub terminal: Node,
    /// The winding's private net, between the winding resistance and the opposing back EMF.
    pub internal: Node,
    /// The common return, which is the group's reference.
    pub common: Node,
    /// The first of the four element ids: source, loop, winding, back EMF.
    pub first_id: ElementId,
}

impl Wiring {
    /// The bench wiring of the drive test: supply 1, terminal 2, the winding's private net 3,
    /// the common return 0, and element ids 10 to 13.
    pub fn bench() -> Self {
        Self {
            supply: 1,
            terminal: 2,
            internal: 3,
            common: 0,
            first_id: 10,
        }
    }
    fn check(self) -> Result<(), Error> {
        let nets = [self.supply, self.terminal, self.internal, self.common];
        if nets.iter().copied().collect::<BTreeSet<_>>().len() != nets.len() {
            return Err(Error::InvalidModel);
        }
        self.first_id.checked_add(3).ok_or(Error::ResourceLimit)?;
        Ok(())
    }
}

/// The shaft boundary the stand provides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Boundary {
    /// The stand holds the shaft at this speed and absorbs the shaft work it takes to do so.
    ImposedSpeed { radians_per_s: f64 },
}

/// How a drive's current is obtained from its terminal voltage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coupling {
    /// The winding is an element of the same electrical group as the supply path, so the rail
    /// and the load settle together in one solve. This is what [`Drive::on_stand`] builds.
    SharedGroup,
    /// The terminal voltage goes to a separate activity which feeds current straight back.
    ZeroDelaySignalLoop,
    /// A separate activity with an explicit exchange interval that separates the updates.
    ExchangeInterval { ns: u64 },
}

impl Coupling {
    /// Admit this coupling, or refuse it and say why. An instantaneous directed loop between
    /// two activities is not supported: it is either unsolvable or silently given a one-tick
    /// delay, and a hidden one-tick delay changes the experiment.
    pub fn admit(self) -> Result<(), Error> {
        match self {
            Self::SharedGroup => Ok(()),
            Self::ExchangeInterval { ns } if ns > 0 => Ok(()),
            Self::ExchangeInterval { .. } => Err(Error::Unsupported(
                "an exchange interval of zero nanoseconds is an instantaneous directed loop",
            )),
            Self::ZeroDelaySignalLoop => Err(Error::Unsupported(
                "sending the terminal voltage to a separate activity and feeding its current \
                 back with no delay is unsupported instantaneous feedback",
            )),
        }
    }
}

/// Where a loss is produced. Stage 07 receives each location exactly once, so nothing is
/// double-counted when it enters the thermal model. The mechanical output is not a loss and is
/// not listed here: the stand absorbs it as work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Location {
    /// The supply and return loop between the source and the motor terminal.
    SupplyLoop,
    /// The motor winding.
    Winding,
}

/// A question asked of a drive model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// The steady rail, current and losses at a fixed speed.
    SteadyRail,
    /// The shaft torque at a fixed speed.
    Torque,
    /// Each loss at its own location.
    Losses,
    /// The current and speed through a startup transient.
    Startup,
}

/// What an ideal observer at the motor terminals reports. It is not an element of the group and
/// draws no current, so reading it cannot change the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable,
}

/// What a rail warning leads to: the terminal waveform it was raised from, the current flowing
/// then, the loop resistance in the selected supply path and the shaft condition at the stand.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub rail_volts: f64,
    pub threshold_volts: f64,
    pub amps: f64,
    pub loop_ohms: f64,
    pub shaft: Boundary,
    /// The terminal trace behind the warning as `(ns, V)`. A steady point has one sample.
    pub waveform: Vec<(u64, f64)>,
}

/// One steady reading of a drive and its supply path, in SI units. At a fixed speed no stored
/// energy changes, so `residual_watts` is the whole power-balance error.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub radians_per_s: f64,
    pub back_emf_v: f64,
    pub amps: f64,
    /// The motor terminal relative to the common return.
    pub rail_volts: f64,
    pub loop_watts: f64,
    pub winding_watts: f64,
    /// The shaft output the stand absorbs.
    pub mechanical_watts: f64,
    /// The power the source delivers.
    pub source_watts: f64,
    pub torque_nm: f64,
    /// Supplied minus both losses, other consumers and shaft output.
    pub residual_watts: f64,
}

/// A drive on a speed-controlled stand, solved with its supply path in one electrical group.
pub struct Stand {
    group: Group,
    drive: Drive,
    wiring: Wiring,
    boundary: Boundary,
    other_amps: f64,
}

impl Drive {
    fn check(self) -> Result<(), Error> {
        let positive = |v: f64| v.is_finite() && v > 0.;
        if !self.supply_volts.is_finite()
            || !positive(self.loop_ohms)
            || !positive(self.winding_ohms)
            || !positive(self.volts_per_radian_per_s)
            || !positive(self.newton_metres_per_amp)
        {
            return Err(Error::InvalidModel);
        }
        Ok(())
    }
    fn elements(self, w: Wiring, radians_per_s: f64) -> [Element; 4] {
        let element = |id, a, b, model| Element { id, a, b, model };
        [
            element(
                w.first_id,
                w.supply,
                w.common,
                Model::Voltage {
                    volts: self.supply_volts,
                },
            ),
            element(
                w.first_id + 1,
                w.supply,
                w.terminal,
                Model::Resistor {
                    ohms: self.loop_ohms,
                },
            ),
            element(
                w.first_id + 2,
                w.terminal,
                w.internal,
                Model::Resistor {
                    ohms: self.winding_ohms,
                },
            ),
            element(
                w.first_id + 3,
                w.internal,
                w.common,
                Model::Voltage {
                    volts: self.volts_per_radian_per_s * radians_per_s,
                },
            ),
        ]
    }
    /// Put this drive on a speed-controlled stand. The winding resistance and the opposing back
    /// EMF join the supply path in one electrical group, so `I = (V_terminal − EMF)/R_winding`
    /// and the loop drop are solved at once and the rail and the load settle together. This
    /// realizes [`Coupling::SharedGroup`]; no voltage leaves the group and no current comes back.
    pub fn on_stand(self, wiring: Wiring, boundary: Boundary) -> Result<Stand, Error> {
        self.on_loaded_stand(wiring,boundary,0.)
    }

    /// A selected shared supply also carries the other simultaneous loads.
    /// Only the selected winding's old constant draw is replaced.
    pub fn on_loaded_stand(self,wiring:Wiring,boundary:Boundary,other_amps:f64)->Result<Stand,Error>{
        if !other_amps.is_finite() || other_amps<0. {return Err(Error::InvalidModel)}
        self.check()?;
        wiring.check()?;
        Coupling::SharedGroup.admit()?;
        let Boundary::ImposedSpeed { radians_per_s } = boundary;
        if !radians_per_s.is_finite() {
            return Err(Error::InvalidModel);
        }
        let mut parts = self.elements(wiring, radians_per_s).to_vec();
        if other_amps>0. {
            parts.push(Element {
                id:wiring.first_id.checked_add(4).ok_or(Error::ResourceLimit)?,
                a:wiring.terminal,
                b:wiring.common,
                model:Model::Current{amps:other_amps},
            });
        }
        let mut built = groups(1, 1, &parts, &[wiring.common])?;
        if built.len() != 1 {
            return Err(Error::Unsupported(
                "the selected supply path and winding are not one connected group",
            ));
        }
        Ok(Stand {
            group: built.remove(0),
            drive: self,
            wiring,
            boundary,
            other_amps,
        })
    }
    /// The algebraic substitute of this drive at a fixed speed: its current, torque and loss
    /// relations with no electrical group and no integration of its own.
    pub fn reduced(self, radians_per_s: f64) -> Result<Reduced, Error> {
        self.check()?;
        if !radians_per_s.is_finite() {
            return Err(Error::InvalidModel);
        }
        Ok(Reduced {
            drive: self,
            radians_per_s,
        })
    }
}

impl Stand {
    /// The electrical group the drive and its supply path share.
    pub fn group(&self) -> &Group {
        &self.group
    }
    /// The selected drive as it stands, including the loop resistance in force.
    pub fn drive(&self) -> Drive {
        self.drive
    }
    /// The shaft boundary at the stand.
    pub fn boundary(&self) -> Boundary {
        self.boundary
    }
    /// The four element ids this drive owns: source, loop, winding, back EMF.
    pub fn element_ids(&self) -> [ElementId; 4] {
        let first = self.wiring.first_id;
        [first, first + 1, first + 2, first + 3]
    }
    /// Impose a new shaft speed. Only the opposing back EMF changes, and the rail and the
    /// current settle again in the same solve.
    pub fn set_speed(&mut self, radians_per_s: f64) -> Result<(), Error> {
        if !radians_per_s.is_finite() {
            return Err(Error::InvalidModel);
        }
        let revision = self.group.revision();
        let id = self.wiring.first_id + 3;
        let volts = self.drive.volts_per_radian_per_s * radians_per_s;
        self.group
            .edit_batch(revision, &[(id, Model::Voltage { volts })])?;
        self.boundary = Boundary::ImposedSpeed { radians_per_s };
        Ok(())
    }
    /// Select a different supply and return conductor. The current is recomputed from the whole
    /// loop, never reused: the motor responds to the wiring change.
    pub fn set_loop_ohms(&mut self, ohms: f64) -> Result<(), Error> {
        if !(ohms.is_finite() && ohms > 0.) {
            return Err(Error::InvalidModel);
        }
        let revision = self.group.revision();
        let id = self.wiring.first_id + 1;
        self.group
            .edit_batch(revision, &[(id, Model::Resistor { ohms })])?;
        self.drive.loop_ohms = ohms;
        Ok(())
    }
    /// The steady reading of this operating point.
    pub fn reading(&self) -> Result<Reading, Error> {
        let [source, supply_loop, winding, emf] = self.element_ids();
        let Boundary::ImposedSpeed { radians_per_s } = self.boundary;
        let amps = self.group.amps(winding)?;
        let rail_volts =
            self.group.volts(self.wiring.terminal)? - self.group.volts(self.wiring.common)?;
        let loop_watts = self.group.watts(supply_loop)?;
        let winding_watts = self.group.watts(winding)?;
        let mechanical_watts = self.group.watts(emf)?;
        let source_watts = -self.group.watts(source)?;
        Ok(Reading {
            radians_per_s,
            back_emf_v: self.drive.volts_per_radian_per_s * radians_per_s,
            amps,
            rail_volts,
            loop_watts,
            winding_watts,
            mechanical_watts,
            source_watts,
            torque_nm: self.drive.newton_metres_per_amp * amps,
            residual_watts: source_watts - loop_watts - winding_watts - mechanical_watts - rail_volts * self.other_amps,
        })
    }
    /// What an ideal observer at the motor terminals reports against a synthetic threshold, and
    /// the warning behind an unavailable reading.
    pub fn observe(&self, threshold_volts: f64) -> Result<(Availability, Option<Warning>), Error> {
        let reading = self.reading()?;
        if reading.rail_volts >= threshold_volts {
            return Ok((Availability::Available, None));
        }
        Ok((
            Availability::Unavailable,
            Some(Warning {
                rail_volts: reading.rail_volts,
                threshold_volts,
                amps: reading.amps,
                loop_ohms: self.drive.loop_ohms,
                shaft: self.boundary,
                waveform: vec![(self.group.time_ns(), reading.rail_volts)],
            }),
        ))
    }
    /// Every loss this drive produces, each at its own location and each exactly once. The
    /// stand owns these element ids from construction, so both readings exist.
    pub fn losses(&self) -> Vec<(Location, f64)> {
        let [_, supply_loop, winding, _] = self.element_ids();
        [
            (Location::SupplyLoop, supply_loop),
            (Location::Winding, winding),
        ]
        .into_iter()
        .filter_map(|(location, id)| self.group.watts(id).ok().map(|watts| (location, watts)))
        .collect()
    }
    /// Whether this stand can answer `question`. It holds the shaft at a fixed speed and keeps
    /// no winding inductance or rotor inertia, so a startup transient belongs to the resolved
    /// drive built by [`Motor::connect`].
    pub fn admits(&self, question: Question) -> Result<(), String> {
        startup_refusal(question, "the speed-controlled stand")
    }
}

/// The algebraic substitute for a resolved drive at a fixed speed: the same current, torque and
/// loss relations with the actual terminal voltage as its input. It owns no electrical group, no
/// unknowns and no integration — the winding solver is absent, not merely ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reduced {
    drive: Drive,
    radians_per_s: f64,
}

/// What the reduced drive draws at a terminal voltage: its current, the torque it makes and each
/// heat contribution separately.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    pub amps: f64,
    pub torque_nm: f64,
    pub winding_watts: f64,
    /// The shaft output, which is not a loss.
    pub mechanical_watts: f64,
}

impl Reduced {
    /// The opposing back EMF at the imposed speed (V).
    pub fn back_emf_v(&self) -> f64 {
        self.drive.volts_per_radian_per_s * self.radians_per_s
    }
    /// `I = (V_terminal − EMF) / R_winding` at the terminal voltage the supply path actually
    /// delivers, with the torque and each heat contribution it implies.
    pub fn at_terminal(&self, terminal_volts: f64) -> Result<Draw, Error> {
        if !terminal_volts.is_finite() {
            return Err(Error::InvalidModel);
        }
        let emf = self.back_emf_v();
        let amps = (terminal_volts - emf) / self.drive.winding_ohms;
        if !amps.is_finite() {
            return Err(Error::NonConverged);
        }
        Ok(Draw {
            amps,
            torque_nm: self.drive.newton_metres_per_amp * amps,
            winding_watts: amps * amps * self.drive.winding_ohms,
            mechanical_watts: emf * amps,
        })
    }
    /// The steady point of the same supply path, solved in closed form so the loop drop and the
    /// winding relation hold at once. This is one algebraic solution over both, not a directed
    /// signal loop between two activities: nothing is fed back with no delay and nothing is
    /// quietly delayed a tick.
    pub fn on_supply(&self, supply_volts: f64, loop_ohms: f64) -> Result<Reading, Error> {
        self.on_loaded_supply(supply_volts,loop_ohms,0.)
    }
    /// The same terminal boundary as a loaded stand, without retaining
    /// its four electrical elements behind the substitute.
    pub fn on_loaded_supply(&self,supply_volts:f64,loop_ohms:f64,other_amps:f64)->Result<Reading,Error>{
        if !other_amps.is_finite() || other_amps<0. || !supply_volts.is_finite() || !(loop_ohms.is_finite() && loop_ohms > 0.) {
            return Err(Error::InvalidModel);
        }
        let emf = self.back_emf_v();
        let amps = (supply_volts - emf - loop_ohms * other_amps) / (loop_ohms + self.drive.winding_ohms);
        if !amps.is_finite() {
            return Err(Error::NonConverged);
        }
        let total=amps+other_amps;
        let rail_volts = supply_volts - loop_ohms * total;
        let draw = self.at_terminal(rail_volts)?;
        let loop_watts = total * total * loop_ohms;
        let source_watts = supply_volts * total;
        Ok(Reading {
            radians_per_s: self.radians_per_s,
            back_emf_v: emf,
            amps,
            rail_volts,
            loop_watts,
            winding_watts: draw.winding_watts,
            mechanical_watts: draw.mechanical_watts,
            source_watts,
            torque_nm: draw.torque_nm,
            residual_watts: source_watts - loop_watts - draw.winding_watts - draw.mechanical_watts - rail_volts * other_amps,
        })
    }
    /// What an ideal observer at the motor terminals reports from the reduced model.
    pub fn observe(
        &self,
        supply_volts: f64,
        loop_ohms: f64,
        threshold_volts: f64,
    ) -> Result<Availability, Error> {
        let reading = self.on_supply(supply_volts, loop_ohms)?;
        Ok(if reading.rail_volts >= threshold_volts {
            Availability::Available
        } else {
            Availability::Unavailable
        })
    }
    /// Each loss at its own location, exactly once, from the same steady point.
    pub fn losses(&self, supply_volts: f64, loop_ohms: f64) -> Result<Vec<(Location, f64)>, Error> {
        let reading = self.on_supply(supply_volts, loop_ohms)?;
        Ok(vec![
            (Location::SupplyLoop, reading.loop_watts),
            (Location::Winding, reading.winding_watts),
        ])
    }
    /// Structurally zero: there is no electrical group here to have unknowns, so the resolved
    /// winding solver is genuinely unloaded while this substitute answers.
    pub fn solver_unknowns(&self) -> usize {
        0
    }
    /// Whether this substitute can answer `question`. A startup transient needs the winding
    /// inductance and the rotor inertia, which the algebraic relations dropped, so it is refused
    /// with that reason rather than answered from a steady model.
    pub fn admits(&self, question: Question) -> Result<(), String> {
        startup_refusal(question, "the steady algebraic substitute")
    }
}

/// The shared refusal: a steady model cannot answer a startup transient.
fn startup_refusal(question: Question, model: &str) -> Result<(), String> {
    match question {
        Question::SteadyRail | Question::Torque | Question::Losses => Ok(()),
        Question::Startup => Err(format!(
            "{model} keeps no winding inductance and no rotor inertia, so it cannot answer a \
             startup transient: select the resolved drive"
        )),
    }
}
