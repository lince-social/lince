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

/// The temperature, layer stack and independent references travel with
/// the assembly. A sheet-only design can omit this part entirely.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub process: Process,
    pub circuit: Circuit,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Measurement {
    pub probe: Probe,
    pub response: Response,
}

impl Measurement {
    pub fn verified(&self) -> bool {
        self.response.resistance_agrees == Some(true)
            && self.response.capacitance_agrees == Some(true)
    }
}

impl Probe {
    pub fn evaluate(&self,layout:&Layout) -> Result<Measurement,String> {
        let (_,response)=self.process.extract(layout,&self.circuit)?;
        Ok(Measurement {probe:self.clone(),response})
    }

    /// Synthetic acceptance reference. At 310 K five squares contribute
    /// 505 Ω. Two contacts add 4 Ω and two vias add 0.5 Ω. The 500-cell
    /// plate gives 50 aF and two vias give 2 aF. These are independent of
    /// the solved mesh and never substituted for its extracted quantities.
    pub fn five_squares() -> Self {
        let terminals=["Vin".to_owned(),"Vout".to_owned()];
        Self {
            process:Process{
                name:"Five squares with two terminal vias".into(),revision:1,
                layers:vec![1,2,3],grid_nm:10,minimum_width_cells:2,minimum_space_cells:1,
                sheet_ohm:100.,contact_ohm:2.,via_ohm:0.25,via_f:1e-18,capacitance_f_per_m2:0.001,
                temperature_coefficient_per_k:0.001,reference_temperature_k:300.,temperature_k:310.,
                terminals:terminals.clone(),
                vias:[[0,5],[50,5]].map(|at|Via{at,from_layer:2,to_layer:3}).to_vec(),
            },
            circuit:Circuit{
                source_v:1.,source_ohm:50.,load_ohm:10_000.,frequency_hz:1e6,elapsed_s:1e-9,
                terminals,reference_ohm:Some(509.5),tolerance_ohm:Some(1e-6),
                reference_f:Some(52e-18),tolerance_f:Some(1e-23),
            },
        }
    }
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
            || !(1e-6..=1e9).contains(&self.sheet_ohm)
            || !(0.0..=1e9).contains(&self.contact_ohm)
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
    use lince_ecad::routing;
    let pins = &design.nets.get(&net).ok_or("Missing probe net")?.pins;
    routing::validate_series_path(design, net)?;
    for (&p, expected) in pins.iter().zip(&circuit.terminals) {
        if &format!("{}.{}", p.instance, p.terminal) != expected {
            return Err("Schematic and board pin identities disagree".into());
        }
    }
    let forms = routing::inspect(design, net, stack)?;
    // Approximate parallel-plate capacitance against the opposite reference plane.
    // Via fringing is intentionally excluded for this two-layer estimate.
    let area: f64 = forms.tracks.iter().map(|t| t.length_m * t.width_m).sum();
    let capacitance = 8.8541878128e-12 * stack.permittivity * area / (stack.board_nm as f64 * 1e-9);
    circuit.solve(forms.resistance, capacitance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ecad::{Copper, Document, Shape, Side, routing};

    fn circuit() -> Circuit {
        Circuit {
            source_v: 1.,
            source_ohm: 50.,
            load_ohm: 10_000.,
            frequency_hz: 1e6,
            elapsed_s: 1e-9,
            terminals: ["1.1".into(), "3.1".into()],
            reference_ohm: None,
            tolerance_ohm: None,
            reference_f: None,
            tolerance_f: None,
        }
    }

    #[test]
    fn nominal_sheet_and_temperature_factor_must_each_be_physical() {
        let mut layout = Layout::default();
        let mut deck = Process {
            name: "Two-terminal test".into(),
            revision: 1,
            layers: vec![1, 2],
            grid_nm: 10,
            minimum_width_cells: 2,
            minimum_space_cells: 1,
            sheet_ohm: 100.,
            contact_ohm: 2.,
            via_ohm: 0.,
            via_f: 0.,
            capacitance_f_per_m2: 0.001,
            temperature_coefficient_per_k: 0.001,
            reference_temperature_k: 300.,
            temperature_k: 310.,
            terminals: circuit().terminals,
            vias: vec![],
        };
        // Five squares at 101 ohms each plus two 2-ohm contacts.
        let (_, response) = deck.extract(&layout, &circuit()).unwrap();
        assert!((response.series_ohm - 509.).abs() < 1e-10);
        deck.temperature_coefficient_per_k = -0.2;
        assert!(deck.extract(&layout, &circuit()).is_err());
        deck.sheet_ohm = -100.;
        layout.resistor.sheet_ohm = -100.;
        assert!(deck.extract(&layout, &circuit()).is_err());
    }

    #[test]
    fn a_series_probe_requires_more_than_connected_pins_and_two_free_ends() {
        let doc = Document::reopen(include_bytes!("../../../../ecad/tests/fixtures/b43.json")).unwrap();
        let stack = routing::Stackup::FR4;
        let probe = |d: &lince_ecad::Design| board(d, 1, &stack, &circuit());
        let mut d = doc.design().clone();
        let valid = probe(&d).unwrap();
        assert!((valid.series_ohm - routing::track_resistance(0.008, 0.0003, 0.000035)).abs() < 1e-12);
        let track =
            |at, end, side| Copper::new(1, at, Shape::Track { end, side, width: 300_000 });
        // Same-face crossing of two non-adjacent tracks. Their endpoints
        // alone still form an apparently valid chain.
        let points = [[2_i64, 2], [8, 6], [3, 6], [10, 2]].map(|p| p.map(|v| v * 1_000_000));
        d.board.copper.remove(&1);
        for (i, segment) in points.windows(2).enumerate() {
            d.board.copper.insert(100 + i as u64, track(segment[0], segment[1], Side::Top));
        }
        assert!(routing::connectivity(&d, 1).unwrap().connected());
        assert!(probe(&d).is_err());
        // Route the two spans on opposite faces through a via.
        let mut d = doc.design().clone();
        let via = [6_000_000, 2_000_000];
        d.board.copper.insert(1, track(points[0], via, Side::Top));
        d.board.copper.insert(
            10,
            Copper::new(1, via, Shape::Via { diameter: 800_000, drill: 300_000 }),
        );
        d.board.copper.insert(11, track(via, points[3], Side::Bottom));
        assert!(probe(&d).unwrap().series_ohm > valid.series_ohm);
        let ring = [[20_i64, 6], [24, 6], [24, 8], [20, 8], [20, 6]]
            .map(|p| p.map(|v| v * 1_000_000));
        for (i, segment) in ring.windows(2).enumerate() {
            d.board.copper.insert(100 + i as u64, track(segment[0], segment[1], Side::Top));
        }
        assert!(routing::connectivity(&d, 1).unwrap().connected());
        assert!(probe(&d).is_err());
    }
}
