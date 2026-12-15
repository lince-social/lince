//! A supplied two-terminal process deck. Sheet cells are solved by the
//! layout owner. Vias are explicit series connections to the next conductor
//! layer. The deliberately limited electrical model is a lumped RC divider.
use super::layout::{Extraction, Layout};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub name: String,
    pub revision: u64,
    /// Ordered from the sheet, through its contact, to the exposed terminal.
    pub layers: Vec<u16>,
    pub grid_nm: u32,
    pub minimum_width_cells: u32,
    pub minimum_space_cells: u32,
    pub sheet_ohm: f64,
    pub contact_ohm: f64,
    pub via_ohm: f64,
    pub via_f: f64,
    pub capacitance_f_per_m2: f64,
    pub temperature_coefficient_per_k: f64,
    pub reference_temperature_k: f64,
    pub temperature_k: f64,
    pub terminals: [String; 2],
    pub vias: Vec<Via>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Via {
    pub at: [u32; 2],
    pub from_layer: u16,
    pub to_layer: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Circuit {
    pub source_v: f64,
    pub source_ohm: f64,
    pub load_ohm: f64,
    pub frequency_hz: f64,
    pub elapsed_s: f64,
    pub terminals: [String; 2],
    pub reference_ohm: Option<f64>,
    pub tolerance_ohm: Option<f64>,
    pub reference_f: Option<f64>,
    pub tolerance_f: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    pub series_ohm: f64,
    pub shunt_f: f64,
    pub dc_current_a: f64,
    pub dc_out_v: f64,
    pub time_constant_s: f64,
    pub step_out_v: f64,
    pub ac_amplitude_v: f64,
    pub phase_rad: f64,
    pub resistance_agrees: Option<bool>,
    pub capacitance_agrees: Option<bool>,
}

impl Circuit {
    pub fn solve(&self, series_ohm: f64, shunt_f: f64) -> Result<Response, String> {
        if !(0.0..=1e15).contains(&series_ohm) || !(0.0..=1.).contains(&shunt_f)
            || !(-1e6..=1e6).contains(&self.source_v) || !(0.0..=1e15).contains(&self.source_ohm)
            || !(1e-12..=1e15).contains(&self.load_ohm) || !(0.0..=1e15).contains(&self.frequency_hz)
            || !(0.0..=1e12).contains(&self.elapsed_s)
            || self.terminals[0] == self.terminals[1]
            || self.terminals.iter().any(|t| t.trim().is_empty() || t.len() > 96)
        {
            return Err("Invalid two-terminal circuit or operating point".into());
        }
        let compare = |value: f64, measured: Option<f64>, tolerance: Option<f64>| {
            match (measured, tolerance) {
                (None, None) => Ok(None),
                (Some(y), Some(d)) if y.is_finite() && d.is_finite() && y >= 0. && d >= 0. => {
                    Ok(Some((value - y).abs() <= d))
                }
                _ => Err("Pair each independent measurement with an absolute tolerance"),
            }
        };
        let total = series_ohm + self.source_ohm;
        let dc_current_a = self.source_v / (total + self.load_ohm);
        let dc_out_v = self.load_ohm * dc_current_a;
        let tau = shunt_f * total * self.load_ohm / (total + self.load_ohm);
        let w = std::f64::consts::TAU * self.frequency_hz * tau;
        Ok(Response {
            series_ohm, shunt_f, dc_current_a, dc_out_v, time_constant_s: tau,
            step_out_v: if tau == 0. { dc_out_v } else { -dc_out_v * (-self.elapsed_s / tau).exp_m1() },
            ac_amplitude_v: dc_out_v.abs() / 1.0f64.hypot(w),
            phase_rad: -w.atan(),
            resistance_agrees: compare(series_ohm, self.reference_ohm, self.tolerance_ohm)?,
            capacitance_agrees: compare(shunt_f, self.reference_f, self.tolerance_f)?,
        })
    }
}

impl Process {
    pub fn extract(&self, layout: &Layout, circuit: &Circuit) -> Result<(Extraction, Response), String> {
        let s = layout.resistor;
        let unique: BTreeSet<_> = self.layers.iter().copied().collect();
        if self.name.trim().is_empty() || self.name.len() > 128 || self.revision == 0
            || !(2..=32).contains(&self.layers.len()) || unique.len() != self.layers.len()
            || self.layers[..2] != [s.layer, s.contact_layer] || s.grid_nm != self.grid_nm
            || self.sheet_ohm != s.sheet_ohm || self.contact_ohm != s.contact_ohm
            || !(2..=4096).contains(&self.minimum_width_cells)
            || !(1..=4096).contains(&self.minimum_space_cells)
            || !(0.0..=1e9).contains(&self.via_ohm)
            || !(0.0..=1.).contains(&self.via_f)
            || !(0.0..=1e3).contains(&self.capacitance_f_per_m2)
            || !(-1.0..=1.).contains(&self.temperature_coefficient_per_k)
            || !(1.0..=5000.).contains(&self.reference_temperature_k)
            || !(1.0..=5000.).contains(&self.temperature_k)
            || self.terminals != circuit.terminals
        {
            return Err("Sheet, process deck or schematic terminals disagree".into());
        }
        if self.vias.len() != 2 * (self.layers.len() - 2) {
            return Err("Each electrode needs exactly one via per upper layer".into());
        }
        for layers in self.layers[1..].windows(2) {
            for at in s.contacts {
                if self.vias.iter().filter(|via| via.at == at
                    && via.from_layer == layers[0] && via.to_layer == layers[1]).count() != 1
                {
                    return Err("Open, duplicate or misplaced via".into());
                }
            }
        }
        let mut local = layout.clone();
        // Relabel the two verified layers for the existing sheet operator.
        local.resistor.layer = 1;
        local.resistor.contact_layer = 2;
        local.resistor.sheet_ohm *= 1. + self.temperature_coefficient_per_k
            * (self.temperature_k - self.reference_temperature_k);
        let extraction = local.extract_with_rules(self.minimum_width_cells, self.minimum_space_cells)?;
        let series = extraction.total_ohm + self.vias.len() as f64 * self.via_ohm;
        let shunt = extraction.area_nm2 as f64 * 1e-18 * self.capacitance_f_per_m2
            + self.vias.len() as f64 * self.via_f;
        Ok((extraction, circuit.solve(series, shunt)?))
    }
}

/// A board path is accepted only as one chain between two named pins.
/// Network branches, interior taps and ambiguous pad contacts need a network solver.
pub fn board(
    design: &lince_ecad::Design,
    net: u64,
    stack: &lince_ecad::routing::Stackup,
    circuit: &Circuit,
) -> Result<Response, String> {
    use lince_ecad::{Shape, Side, routing};
    use std::collections::BTreeMap;
    let pins = &design.nets.get(&net).ok_or("Missing probe net")?.pins;
    if pins.len() != 2 || !routing::connectivity(design, net)?.connected() {
        return Err("Probe needs one connected two-pin net".into());
    }
    let mut degree = BTreeMap::<([i64; 2], bool), usize>::new();
    for copper in design.board.copper.values().filter(|c| c.net == net) {
        let (a, b) = match &copper.shape {
            Shape::Track { end, side, .. } => {
                let top = *side == Side::Top;
                ((copper.at, top), (*end, top))
            }
            Shape::Via { .. } => ((copper.at, true), (copper.at, false)),
        };
        *degree.entry(a).or_default() += 1;
        *degree.entry(b).or_default() += 1;
    }
    let mut ends = degree.iter().filter_map(|(&(p, _), &d)| (d == 1).then_some(p)).collect::<Vec<_>>();
    let mut schematic = Vec::new();
    for (&p, expected) in pins.iter().zip(&circuit.terminals) {
        if &format!("{}.{}", p.instance, p.terminal) != expected {
            return Err("Schematic and board pin identities disagree".into());
        }
        schematic.push(design.select(p).ok_or("Missing board terminal")?.board_at);
    }
    ends.sort_unstable();
    schematic.sort_unstable();
    if ends != schematic || degree.values().any(|&v| v > 2) {
        return Err("Probe requires an unbranched chain ending at the selected pins".into());
    }
    let forms = routing::inspect(design, net, stack)?;
    // Approximate parallel-plate capacitance against the opposite reference plane.
    // Via fringing is intentionally excluded for this two-layer estimate.
    let area: f64 = forms.tracks.iter().map(|t| t.length_m * t.width_m).sum();
    let capacitance = 8.8541878128e-12 * stack.permittivity * area / (stack.board_nm as f64 * 1e-9);
    circuit.solve(forms.resistance, capacitance)
}
