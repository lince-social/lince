//! Classical one-sided open-circuit voltage noise at thermal equilibrium.
use crate::{Error, Group, Model, Node};
pub const METHOD: &str = "johnson-rc/1";
/// The method of [`Group::network_noise`].
pub const NETWORK_METHOD: &str = "nyquist-network/1";
const BOLTZMANN: f64 = 1.380649e-23;
/// The temperatures, kelvin, a noise computation accepts.
pub const KELVIN: std::ops::RangeInclusive<f64> = 1.0..=2000.;

pub struct ThermalNoise {
    flat: f64,
    tau: f64,
}

impl Group {
    pub fn thermal_noise(&self, a: Node, b: Node, kelvin: f64) -> Result<ThermalNoise, Error> {
        if !KELVIN.contains(&kelvin) || a == b {
            return Err(Error::InvalidModel);
        }
        let pins = (self.state.node(a)?, self.state.node(b)?);
        let mut resistor = None;
        let mut capacitance = None;
        for (p, m) in self.state.ports.iter().zip(&self.state.models) {
            if (p.a, p.b) != pins && (p.b, p.a) != pins {
                return Err(Error::InvalidModel);
            }
            match *m {
                Model::Resistor { ohms } if resistor.is_none() => resistor = Some(ohms),
                Model::Capacitor { farads, .. } if capacitance.is_none() => {
                    capacitance = Some(farads)
                }
                _ => return Err(Error::InvalidModel),
            }
        }
        let r = resistor.ok_or(Error::InvalidModel)?;
        let tau = r * capacitance.unwrap_or_default();
        let flat = 4. * BOLTZMANN * kelvin * r;
        if !tau.is_finite() || !flat.is_finite() {
            return Err(Error::InvalidModel);
        }
        Ok(ThermalNoise { flat, tau })
    }
}
impl Group {
    /// The one-sided open-circuit thermal noise density (V²/Hz) of `a` relative to `b` at `hz`:
    /// 4kT·Re Z(f), with Z the impedance between them ([`Group::impedance`]). This is Nyquist's
    /// theorem for a reciprocal passive network in thermal equilibrium at `kelvin`, every
    /// independent source zeroed. A junction, a controlled source or a heat element is neither
    /// passive nor reciprocal, so a group holding one is refused.
    pub fn network_noise(&self, a: Node, b: Node, kelvin: f64, hz: f64) -> Result<f64, Error> {
        if !KELVIN.contains(&kelvin) {
            return Err(Error::InvalidModel);
        }
        if self.state.models.iter().any(|m| {
            matches!(
                m,
                Model::Diode { .. }
                    | Model::Controlled { .. }
                    | Model::Heat { .. }
                    | Model::Regulator { .. }
            )
        }) {
            return Err(Error::Unsupported(
                "thermal noise is computed for networks of resistors, switches, capacitors, \
                 inductors and independent sources only: a junction's shot noise and an active \
                 source's or a regulator's noise are not modelled",
            ));
        }
        let z = self.impedance(hz, a, b)?;
        let density = 4. * BOLTZMANN * kelvin * z.real;
        if !density.is_finite() {
            return Err(Error::InvalidModel);
        }
        // Re Z of a passive network is never negative; a rounding residue below zero is none.
        Ok(density.max(0.))
    }
}
impl ThermalNoise {
    pub fn density(&self, hz: f64) -> Result<f64, Error> {
        if !(0.0..=1e9).contains(&hz) {
            return Err(Error::InvalidModel);
        }
        let factor = 1f64.hypot(std::f64::consts::TAU * self.tau * hz);
        Ok(self.flat / factor / factor)
    }
    pub fn variance(&self, lo: f64, hi: f64) -> Result<f64, Error> {
        self.density(lo)?;
        self.density(hi)?;
        if lo >= hi {
            return Err(Error::InvalidModel);
        }
        let scale = std::f64::consts::TAU * self.tau;
        // atan subtraction as a single atan2 avoids cancellation in narrow bands.
        let bandwidth = if scale == 0. {
            hi - lo
        } else {
            (scale * (hi - lo)).atan2(1. + (scale * lo) * (scale * hi)) / scale
        };
        let variance = self.flat * bandwidth;
        if !variance.is_finite() {
            return Err(Error::InvalidModel);
        }
        Ok(variance)
    }
}
