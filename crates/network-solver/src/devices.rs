//! Characterized devices built from the solver's own elements: a bipolar transistor, a zener
//! reference, an NTC thermistor and a three-terminal linear regulator. Each returns plain
//! [`Element`]s, so a device is solved, stepped, checkpointed and fingerprinted exactly as the
//! elements it is made of.
//!
//! **Conditions are explicit.** Every device is evaluated at a stated temperature
//! ([`Conditions`]); nothing defaults to a room temperature behind the caller's back.
//!
//! **Assumptions are stated, not implied.** [`TRANSISTOR_ASSUMPTIONS`],
//! [`ZENER_ASSUMPTIONS`] and [`THERMISTOR_ASSUMPTIONS`] list what each model leaves out. A
//! result outside them is not a result of the model.
//!
//! **Numerical limits are the solver's.** The junctions are [`Model::Diode`]s: their
//! exponential is limited per Newton iteration, and a junction driven far beyond a few hundred
//! thermal voltages overflows to a refusal, never to a clamped value.
use crate::{Element, ElementId, Error, Model, Node, RegulatorLaw};

/// Boltzmann's constant over the elementary charge (V/K).
pub const VOLTS_PER_KELVIN: f64 = 1.380_649e-23 / 1.602_176_634e-19;

/// The physical conditions a device is evaluated at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditions {
    pub kelvin: f64,
}
impl Conditions {
    /// kT/q at the stated temperature.
    pub fn thermal_volts(self) -> Result<f64, Error> {
        if !(self.kelvin.is_finite() && self.kelvin > 0.) {
            return Err(Error::InvalidModel);
        }
        Ok(VOLTS_PER_KELVIN * self.kelvin)
    }
}

pub const TRANSISTOR_ASSUMPTIONS: &[&str] = &[
    "Ebers–Moll transport model: ideal junctions with emission coefficient 1",
    "no Early effect, no high-level injection, no base, emitter or collector resistance",
    "no junction or diffusion capacitance: the transistor itself stores no charge",
    "the saturation current is taken as given at the stated temperature; only kT/q follows it",
];
pub const ZENER_ASSUMPTIONS: &[&str] = &[
    "breakdown is an ideal junction in series with the breakdown voltage",
    "the knee sharpness is the junction's own, with no separate breakdown emission coefficient",
    "the breakdown voltage has no temperature coefficient",
];
pub const THERMISTOR_ASSUMPTIONS: &[&str] = &[
    "the B-parameter equation R = R0·exp(B·(1/T − 1/T0)) holds over the requested range",
    "the thermistor is at the stated temperature: no self-heating, no thermal lag",
];

pub const REGULATOR_ASSUMPTIONS: &[&str] = &[
    "piecewise linear: regulated, in dropout or at its current limit, with no transition region \
     between them",
    "line and load regulation are constant slopes about the stated output voltage and input",
    "the dropout voltage and the quiescent current do not depend on the load or the temperature",
    "the output responds at once: no loop bandwidth, no output impedance beyond the load \
     regulation, no thermal shutdown",
];

/// A three-terminal linear regulator on `input`, `ground` and `output`: its quiescent current
/// `quiescent_amps` from input to ground, which is also the element its output reads the input
/// voltage across; its output from `output` to `ground` holding `law`; and a controlled source
/// drawing the delivered current from input to ground, so the input carries the output current
/// plus the quiescent one. `ids` are those three elements, in that order.
pub fn regulator(
    ids: [ElementId; 3],
    [input, ground, output]: [Node; 3],
    law: RegulatorLaw,
    quiescent_amps: f64,
) -> Result<[Element; 3], Error> {
    if input == ground || output == ground || input == output {
        return Err(Error::InvalidModel);
    }
    if !(quiescent_amps.is_finite() && quiescent_amps >= 0.) {
        return Err(Error::InvalidModel);
    }
    let regulated = Model::Regulator { input: ids[0], law };
    if !regulated.valid() {
        return Err(Error::InvalidModel);
    }
    Ok([
        Element {
            id: ids[0],
            a: input,
            b: ground,
            model: Model::Current {
                amps: quiescent_amps,
            },
        },
        Element {
            id: ids[1],
            a: output,
            b: ground,
            model: regulated,
        },
        // The output branch carries its current from output to ground inside, so the current
        // delivered is minus it; drawn from input to ground here.
        Element {
            id: ids[2],
            a: input,
            b: ground,
            model: Model::Controlled {
                source: ids[1],
                gain: -1.,
            },
        },
    ])
}

/// A bipolar transistor's transport parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bipolar {
    /// The transport saturation current IS (A).
    pub saturation_amps: f64,
    /// The forward common-emitter current gain BF.
    pub forward_beta: f64,
    /// The reverse common-emitter current gain BR.
    pub reverse_beta: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    Npn,
    Pnp,
}

/// Where a transistor sits and which element ids it may use: the forward junction, the reverse
/// junction, the forward transport source and the reverse transport source, in that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub collector: Node,
    pub base: Node,
    pub emitter: Node,
    pub ids: [ElementId; 4],
}

impl Bipolar {
    /// The four elements of the Ebers–Moll injection model. With αF = BF/(1+BF) and
    /// αR = BR/(1+BR), the forward junction (base–emitter) has saturation current IS/αF and the
    /// reverse junction (base–collector) IS/αR. A source of αF times the forward junction's
    /// current runs from the collector to the base, and one of αR times the reverse junction's
    /// current from the emitter to the base. For an NPN transistor this gives
    /// `IC = IS·(e^(VBE/VT) − e^(VBC/VT)) − (IS/BR)·(e^(VBC/VT) − 1)` and
    /// `IB = (IS/BF)·(e^(VBE/VT) − 1) + (IS/BR)·(e^(VBC/VT) − 1)`. A PNP transistor is the same
    /// with every junction and source reversed.
    pub fn elements(
        self,
        polarity: Polarity,
        at: Placement,
        conditions: Conditions,
    ) -> Result<[Element; 4], Error> {
        let positive = |v: f64| v.is_finite() && v > 0.;
        if !positive(self.saturation_amps)
            || !positive(self.forward_beta)
            || !positive(self.reverse_beta)
        {
            return Err(Error::InvalidModel);
        }
        let mut seen = at.ids.to_vec();
        seen.sort_unstable();
        seen.dedup();
        if seen.len() != 4 {
            return Err(Error::DuplicateId);
        }
        let thermal_volts = conditions.thermal_volts()?;
        let alpha_f = self.forward_beta / (1. + self.forward_beta);
        let alpha_r = self.reverse_beta / (1. + self.reverse_beta);
        let diode = |saturation_amps: f64| Model::Diode {
            saturation_amps,
            thermal_volts,
        };
        let [forward, reverse, transport_f, transport_r] = at.ids;
        let (b, c, e) = (at.base, at.collector, at.emitter);
        // NPN: junctions from the base, sources into the base. PNP: everything reversed.
        let orient = |x: Node, y: Node| match polarity {
            Polarity::Npn => (x, y),
            Polarity::Pnp => (y, x),
        };
        let element = |id, (a, b): (Node, Node), model| Element { id, a, b, model };
        Ok([
            element(forward, orient(b, e), diode(self.saturation_amps / alpha_f)),
            element(reverse, orient(b, c), diode(self.saturation_amps / alpha_r)),
            element(
                transport_f,
                orient(c, b),
                Model::Controlled {
                    source: forward,
                    gain: alpha_f,
                },
            ),
            element(
                transport_r,
                orient(e, b),
                Model::Controlled {
                    source: reverse,
                    gain: alpha_r,
                },
            ),
        ])
    }
}

/// A zener diode: a forward junction from anode to cathode, and in reverse a junction from the
/// cathode to `inner` in series with `breakdown_volts` from `inner` to the anode. `ids` are the
/// forward junction, the breakdown junction and the breakdown source.
#[allow(clippy::too_many_arguments)]
pub fn zener(
    ids: [ElementId; 3],
    anode: Node,
    cathode: Node,
    inner: Node,
    breakdown_volts: f64,
    saturation_amps: f64,
    conditions: Conditions,
) -> Result<[Element; 3], Error> {
    if !(breakdown_volts.is_finite() && breakdown_volts > 0.)
        || !(saturation_amps.is_finite() && saturation_amps > 0.)
    {
        return Err(Error::InvalidModel);
    }
    if inner == anode || inner == cathode || anode == cathode {
        return Err(Error::InvalidModel);
    }
    let junction = Model::Diode {
        saturation_amps,
        thermal_volts: conditions.thermal_volts()?,
    };
    Ok([
        Element {
            id: ids[0],
            a: anode,
            b: cathode,
            model: junction,
        },
        Element {
            id: ids[1],
            a: cathode,
            b: inner,
            model: junction,
        },
        Element {
            id: ids[2],
            a: inner,
            b: anode,
            model: Model::Voltage {
                volts: breakdown_volts,
            },
        },
    ])
}

/// An NTC thermistor by its B parameter: `r0_ohms` at `t0_kelvin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thermistor {
    pub r0_ohms: f64,
    pub t0_kelvin: f64,
    pub beta_kelvin: f64,
}
impl Thermistor {
    /// The resistor the thermistor is at the stated temperature.
    pub fn at(self, conditions: Conditions) -> Result<Model, Error> {
        conditions.thermal_volts()?;
        let positive = |v: f64| v.is_finite() && v > 0.;
        if !positive(self.r0_ohms) || !positive(self.t0_kelvin) || !positive(self.beta_kelvin) {
            return Err(Error::InvalidModel);
        }
        let ohms = self.r0_ohms
            * (self.beta_kelvin * (1. / conditions.kelvin - 1. / self.t0_kelvin)).exp();
        if !positive(ohms) {
            return Err(Error::InvalidModel);
        }
        Ok(Model::Resistor { ohms })
    }
}
