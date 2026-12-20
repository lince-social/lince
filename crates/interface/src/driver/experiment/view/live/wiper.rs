//! Inspect the accepted electrical state without attaching a second load.
use super::{Live, held};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::driver::experiment::view) struct Reading {
    pub volts: f64,
    pub entering_a: f64,
    pub leaving_a: f64,
    pub delivered_a: f64,
    pub meter_a: f64,
}

impl Live {
    pub(in crate::driver::experiment::view) fn wiper(
        &self,
        control: &str,
    ) -> Result<Reading, String> {
        let name = control
            .strip_suffix(" position")
            .ok_or("Choose a track position.")?;
        let link = self
            .bindings()
            .values()
            .find(|b| b.key.occurrence == name && b.definition.interface == "track/1")
            .ok_or_else(|| format!("No track/1 model on {name}."))?;
        if link.refused.is_some() || link.definition.ports != ["VIN", "SENSE", "RET"] {
            return Err("Review the ordered VIN, SENSE and RET port map.".into());
        }
        let &[vin, sense, ret] = link.key.ports.as_slice() else {
            return Err("Missing electrical ports.".into());
        };
        if vin == sense || sense == ret || ret == vin || sense == 0 {
            return Err("The three track terminals must reach distinct nets.".into());
        }
        let delivered_a = -self.supply_amps()?;
        let bench = self
            .groups
            .iter()
            .map(held)
            .find(|b| b.group().has_node(sense))
            .ok_or("No solved wiper node.")?;
        let g = bench.group();
        let read = |n| g.volts(n).map_err(|e|format!("Unavailable electrical reading · {e:?}"));
        let mut r = Reading {
            volts: read(sense)? - read(ret)?,
            entering_a: 0.,
            leaving_a: 0.,
            meter_a: 0.,
            delivered_a,
        };
        for e in g.elements() {
            if (e.a == sense) == (e.b == sense) {
                continue;
            }
            let out =
                g.amps(e.id).map_err(|e|format!("Unavailable electrical reading · {e:?}"))? * if e.a == sense { 1. } else { -1. };
            if e.id == self.load {
                r.meter_a = out;
            }
            if out < 0. {
                r.entering_a -= out;
            } else {
                r.leaving_a += out;
            }
        }
        if [r.volts, r.entering_a, r.leaving_a, r.meter_a, r.delivered_a]
            .iter()
            .any(|v| !v.is_finite())
        {
            return Err("Some track quantities are unavailable.".into());
        }
        Ok(r)
    }
}
