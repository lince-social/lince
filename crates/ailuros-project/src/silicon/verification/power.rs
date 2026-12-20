//! Replay a repeated tile at one pair per clock after pipeline fill.
//! Dynamic energy charges each rising capacitance once. This includes
//! input drivers and output loads and excludes unmodelled glitch energy.
use super::*;
use crate::silicon::{gates::Function, layout::End, models::Models};
use lince_mixed_signal::hdl::sv::pixels::Vector;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub ambient_c: f64,
    pub k_per_w: f64,
    pub power_mw: f64,
    pub output_load_ff: f64,
    pub reserve_percent: f64,
    pub junction_limit_c: f64,
}
impl Budget {
    pub fn check(self) -> Result<(), String> {
        if !(-100.0..=300.).contains(&self.ambient_c)
            || !(0.001..=1e6).contains(&self.k_per_w)
            || !(1e-8..=1e6).contains(&self.power_mw)
            || !(0.0..=1e7).contains(&self.output_load_ff)
            || !(0.0..=500.).contains(&self.reserve_percent)
            || !(self.ambient_c..=500.).contains(&self.junction_limit_c)
        {
            return Err("Review ambient and junction temperatures, heat path, output load, reserve and rail power.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub pairs: usize,
    pub capacitive_ff: f64,
    pub with_wires_ff: f64,
    pub leakage_nw: f64,
    pub transitions: BTreeMap<String, usize>,
}
fn rises(plan: &Plan, work: &[Vector]) -> Result<BTreeMap<String, usize>, String> {
    if work.is_empty() || work.len() > 100000 || work.windows(2).any(|p| p[0].ns >= p[1].ns) {
        return Err("Use a measured and ordered pixel tile.".into());
    }
    let mut counts = BTreeMap::new();
    let mut previous = BTreeMap::new();
    for sample in work.last().into_iter().chain(work) {
        let mut bits = BTreeMap::new();
        for (name, byte) in [("pixel", sample.pixel), ("bias", sample.bias)] {
            for i in 0..8 {
                bits.insert(format!("{name}[{i}]"), byte & (1 << i) != 0);
            }
        }
        for g in &plan.gates {
            let bit = |n: usize| {
                bits.get(&g.from[n])
                    .copied()
                    .ok_or_else(|| format!("Undriven {}.", g.from[n]))
            };
            let v = match g.function {
                Function::Dff => bit(0)?,
                Function::And => bit(0)? & bit(1)?,
                Function::Or => bit(0)? | bit(1)?,
                Function::Xor => bit(0)? ^ bit(1)?,
            };
            bits.insert(g.to.clone(), v);
        }
        for (wire, level) in &bits {
            let n = counts.entry(wire.clone()).or_insert(0);
            if *level && previous.get(wire) == Some(&false) {
                *n += 1;
            }
        }
        previous = bits;
    }
    counts.insert("clk".into(), work.len());
    Ok(counts)
}
pub fn activity(
    l: &Layout,
    plan: &Plan,
    t: &Technology,
    spef: &Parasitics,
    work: &[Vector],
    logical: &BTreeMap<String, String>,
    b: Budget,
) -> Result<Activity, String> {
    let transitions = rises(plan, work)?;
    let mut cells = 0.;
    let mut wires = 0.;
    let mut leakage = 0.;
    for part in l.components.values() {
        let c = &t.models.circuits[&part.cell];
        for m in c.transistors.values() {
            leakage += f64::from(m.width_nm) * 1e-3 * t.models.devices[&m.model].leakage_nw_um;
        }
    }
    for (id, signal) in logical {
        let factor = *transitions
            .get(signal)
            .ok_or_else(|| format!("No activity for {signal}."))? as f64
            / work.len() as f64;
        let net = spef.get(id).ok_or_else(|| format!("Missing SPEF {id}."))?;
        wires += factor * net.capacitance_ff;
        for End { instance, pin } in &l.nets[id].ends {
            if instance == "PIN" {
                if pin.starts_with("result[") {
                    cells += b.output_load_ff * factor
                }
                continue;
            }
            let c = &t.models.circuits[&l.components[instance].cell];
            for device in c.transistors.values().filter(|m| &m.gate == pin) {
                cells += factor
                    * f64::from(device.width_nm)
                    * 1e-3
                    * t.models.devices[&device.model].gate_ff_um;
            }
            if pin == &c.output
                && let Some(cell) = t
                    .cells
                    .cells
                    .values()
                    .find(|v| v.name == l.components[instance].cell)
            {
                // Effective internal switched capacitance of the selected cell.
                cells += factor * cell.capacitance_ff;
            }
        }
    }
    Ok(Activity {
        pairs: work.len(),
        capacitive_ff: cells,
        with_wires_ff: cells + wires,
        leakage_nw: leakage,
        transitions,
    })
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heat {
    pub before_mw: f64,
    pub dynamic_mw: f64,
    pub leakage_mw: f64,
    pub reserved_mw: f64,
    pub power_margin_mw: f64,
    pub junction_c: f64,
    pub thermal_margin_c: f64,
    pub iterations: usize,
}
impl Activity {
    pub fn solve(
        &self,
        model: &Models,
        point: &Conditions,
        period_ns: f64,
        b: Budget,
        limit: f64,
    ) -> Result<Heat, String> {
        b.check()?;
        let scale = point.voltage.powi(2) * 1e-3 / period_ns;
        let before_mw = self.capacitive_ff * scale;
        let dynamic_mw = self.with_wires_ff * scale;
        let mut junction = b.ambient_c;
        for iterations in 1..=256 {
            let hot = junction.max(point.temperature_c);
            let leakage_mw = self.leakage_nw
                * 1e-6
                * (point.voltage / model.reference_voltage)
                * point.process_factor
                * ((hot - model.reference_c) * model.leakage_per_k).exp();
            let reserved_mw = (dynamic_mw + leakage_mw) * (1. + b.reserve_percent / 100.);
            let next = b.ambient_c + reserved_mw * 1e-3 * b.k_per_w;
            if !next.is_finite() || next > 1e6 {
                return Err(format!("No bounded thermal solution at {}.", point.corner));
            }
            if (next - junction).abs() <= 1e-6 {
                return Ok(Heat {
                    before_mw,
                    dynamic_mw,
                    leakage_mw,
                    reserved_mw,
                    power_margin_mw: b.power_mw - reserved_mw,
                    junction_c: next,
                    thermal_margin_c: b.junction_limit_c.min(limit) - next,
                    iterations,
                });
            }
            junction = next;
        }
        Err(format!(
            "Leakage feedback failed to converge at {}.",
            point.corner
        ))
    }
}
