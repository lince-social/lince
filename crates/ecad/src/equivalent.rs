//! The DC driving-point equivalent of B44's conducting driver plus its return.
use crate::powered::{Lamp, Reading};
const MIN: f64 = 50.;
const MAX: f64 = 400.;
pub const PORTS: [&str; 2] = ["LAMP+", "LAMP−"];
#[derive(Debug, Clone, Copy)]
pub struct OperatingPoint {
    pub source_revision: u64,
    pub supply_v: f64,
    pub load_ohm: f64,
    pub time_ns: u64,
    pub gate_high: bool,
    pub return_closed: bool,
}
impl OperatingPoint {
    pub fn fixture(load_ohm: f64) -> Self {
        Self {
            source_revision: 1,
            supply_v: 5.,
            load_ohm,
            time_ns: 20_000_000,
            gate_high: true,
            return_closed: true,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct PortReading {
    pub volts: f64,
    pub amps: f64,
    pub watts: f64,
}
#[derive(Debug)]
pub struct Equivalent {
    pub source_revision: u64,
    pub open_volts: f64,
    pub series_ohm: f64,
    pub max_v_error: f64,
    pub max_a_error: f64,
    pub calibration_points: u32,
}
fn measured(load: f64, t: u64) -> Result<Reading, String> {
    let mut lamp = Lamp::new(73).map_err(|e| format!("{e:?}"))?;
    lamp.load(load).map_err(|e| format!("{e:?}"))?;
    if t % 1_000_000 != 0 || !(20_000_000..=100_000_000).contains(&t) {
        return Err("sample outside the 1 ms validated grid".into());
    }
    let mut r = lamp.step(true).map_err(|e| format!("{e:?}"))?;
    while r.ns < t {
        r = lamp.step(false).map_err(|e| format!("{e:?}"))?;
    }
    Ok(r)
}
impl Equivalent {
    /// Identify the two-port slope from two independent terminated M6 solutions.
    /// Additional loads and times are held out of the fit. The exact B44 switch
    /// on resistance supplies a separate closed-form comparison.
    pub fn identify() -> Result<Self, String> {
        let a = measured(MIN, 20_000_000)?;
        let b = measured(MAX, 20_000_000)?;
        if (a.amps - b.amps).abs() < 1e-12 {
            return Err("singular port identification".into());
        }
        let series = (b.volts - a.volts) / (a.amps - b.amps);
        let open = a.volts + series * a.amps;
        if !series.is_finite() || series < 0. || !open.is_finite() {
            return Err("unsupported active or nonlinear port".into());
        }
        let mut model = Self {
            source_revision: 1,
            open_volts: open,
            series_ohm: series,
            max_v_error: 0.,
            max_a_error: 0.,
            calibration_points: 2,
        };
        for (load, ns) in [(75., 20_000_000), (100., 60_000_000), (300., 100_000_000)] {
            let p = OperatingPoint {
                time_ns: ns,
                ..OperatingPoint::fixture(load)
            };
            let fit = model.sample(p)?;
            let dc = measured(load, ns)?;
            let independent = 5. / (load + 0.2);
            model.max_v_error = model
                .max_v_error
                .max((fit.volts - dc.volts).abs())
                .max((fit.volts - independent * load).abs());
            model.max_a_error = model
                .max_a_error
                .max((fit.amps - dc.amps).abs())
                .max((fit.amps - independent).abs());
        }
        if model.max_v_error > 1e-5 || model.max_a_error > 1e-7 {
            return Err("reduction exceeded port tolerances".into());
        }
        Ok(model)
    }
    pub fn sample(&self, p: OperatingPoint) -> Result<PortReading, String> {
        if self.source_revision != p.source_revision
            || p.supply_v != 5.
            || !(MIN..=MAX).contains(&p.load_ohm)
            || !(20_000_000..=100_000_000).contains(&p.time_ns)
            || p.time_ns % 1_000_000 != 0
            || !p.gate_high
            || !p.return_closed
        {
            return Err("outside verified DC envelope".into());
        }
        let amps = self.open_volts / (p.load_ohm + self.series_ohm);
        let volts = amps * p.load_ohm;
        Ok(PortReading {
            volts,
            amps,
            watts: volts * amps,
        })
    }
    pub fn compare(&self, p: OperatingPoint) -> Result<(PortReading, Reading), String> {
        let reduced = self.sample(p)?;
        Ok((reduced, measured(p.load_ohm, p.time_ns)?))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_ports_load_the_source_and_refuse_transients() {
        let r = Equivalent::identify().unwrap();
        assert!((r.series_ohm - 0.2).abs() < 1e-5);
        let p = OperatingPoint::fixture(150.);
        let (a, b) = r.compare(p).unwrap();
        assert!((a.watts - b.watts).abs() < 1e-7);
        for q in [
            OperatingPoint::fixture(10.),
            OperatingPoint {
                gate_high: false,
                ..p
            },
            OperatingPoint { time_ns: 0, ..p },
            OperatingPoint {
                source_revision: 9,
                ..p
            },
        ] {
            assert!(r.sample(q).is_err());
        }
    }
}
