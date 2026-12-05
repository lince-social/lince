//! Named, temperature-sensitive filter instances behind explicit electrical terminals.
use crate::dialect::{PassiveModel, Profile, Provenance};
use lince_network_solver::{Element, Model, groups};

pub const TERMINALS: [&str; 3] = ["drive", "sense", "return"];
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub ohms_at_298k: f64,
    pub farads: f64,
    pub kelvin: f64,
    pub lux: f64,
}
impl Parameters {
    pub fn netlist(self) -> Result<String, String> {
        if !(1.0..=1e6).contains(&self.ohms_at_298k)
            || !(1e-12..=1e-2).contains(&self.farads)
            || !(250.0..=400.0).contains(&self.kelvin)
            || !(0.0..=100000.0).contains(&self.lux)
        {
            return Err("Expected 1–1M Ω, 1 pF–10 mF, 250–400 K and 0–100000 lx".into());
        }
        let r = self.effective_ohms();
        Ok(format!(
            ".subckt Filter drive sense return\nR1 drive sense {r:e}\nC1 sense return {:e}\n.ends Filter",
            self.farads
        ))
    }
    fn effective_ohms(self) -> f64 {
        self.ohms_at_298k * (1.0 + 0.0039 * (self.kelvin - 298.15))
    }
    fn photocurrent(self) -> f64 {
        self.lux * 1e-9
    }
}
#[derive(Debug)]
pub struct Sample {
    pub time_ns: u64,
    pub pwm_v: f64,
    pub sense_v: [f64; 2],
    pub reference_v: f64,
}
/// Two instances share the stimulus and return but never a storage node. At each edge
/// the old plateau ends first, preserving capacitor voltage across source edits.
pub fn replay(p: Parameters, terminals: &[&str], duty_percent: u8) -> Result<Vec<Sample>, String> {
    let source = p.netlist()?;
    let model = PassiveModel::parse(
        Profile::PassiveSpiceV1,
        &source,
        terminals,
        Provenance {
            revision: "filter/1".into(),
            origin: "Lince linear environmental fixture".into(),
            reuse_terms: "workspace fixture".into(),
        },
    )?;
    if !(1..=99).contains(&duty_percent) {
        return Err("PWM duty must be between 1 and 99 percent".into());
    }
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 3.3 },
    }];
    for (index, sense) in [2, 3].into_iter().enumerate() {
        let base = 10 + 10 * index as u64;
        elements.extend(model.instantiate(&[1, sense, 0], 100 + base, base)?);
        elements.push(Element {
            id: base + 2,
            a: 0,
            b: sense,
            model: Model::Current {
                amps: p.photocurrent(),
            },
        });
    }
    let err = |e| format!("M6 filter: {e:?}");
    let mut group = groups(1, 1, &elements, &[0])
        .map_err(err)?
        .pop()
        .ok_or("no connected filter")?;
    let mut rows = Vec::new();
    let mut reference = 0.0;
    let period = 1_000_000u64;
    let high = period * u64::from(duty_percent) / 100;
    for cycle in 0..3 {
        for (volts, end) in [(3.3, cycle * period + high), (0., (cycle + 1) * period)] {
            let dt = (end - group.time_ns()) as f64 * 1e-9;
            group
                .edit(group.revision(), 1, Model::Voltage { volts })
                .map_err(err)?;
            group.advance_to(end).map_err(err)?;
            let target = volts + p.photocurrent() * p.effective_ohms();
            reference =
                target + (reference - target) * (-dt / (p.effective_ohms() * p.farads)).exp();
            rows.push(Sample {
                time_ns: end,
                pwm_v: volts,
                sense_v: [group.volts(2).map_err(err)?, group.volts(3).map_err(err)?],
                reference_v: reference,
            });
        }
    }
    Ok(rows)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_instances_follow_pwm() {
        let p = Parameters {
            ohms_at_298k: 1000.,
            farads: 1e-6,
            kelvin: 308.15,
            lux: 1000.,
        };
        for row in replay(p, &TERMINALS, 35).unwrap() {
            for v in row.sense_v {
                assert!((v - row.reference_v).abs() < 0.015);
            }
            assert!((row.sense_v[0] - row.sense_v[1]).abs() < 1e-9);
        }
        assert!(replay(p, &["drive", "return", "sense"], 35).is_err());
    }
}
