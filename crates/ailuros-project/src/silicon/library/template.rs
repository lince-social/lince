//! Small, editable example models. Their numerical values are illustrative.
//! The user supplies LEF, Liberty, extraction rules and manufacturing terms.
use super::*;
use crate::silicon::{
    gates::{Cell, Function},
    models::{Behavior, Channel, Circuit, Model, Transistor},
    technology::Routing,
};

pub fn kit() -> Kit {
    Kit {
        dbu_per_um: 1000,
        voltage: [0.8, 1.2],
        temperature_c: [-20., 125.],
        routing: Routing {
            power: "VDD".into(),
            ground: "VSS".into(),
            first: "M1".into(),
            last: "M4".into(),
            rail: "M1".into(),
            horizontal: "M3".into(),
            vertical: "M2".into(),
            clock_buffer: "CKBUF".into(),
            core_space_um: 1.,
            rail_width_um: 0.1,
            strap_width_um: 0.1,
            strap_pitch_um: 2.,
            strap_offset_um: 0.3,
        },
    }
}
pub fn stack() -> Stack {
    let mut layers = BTreeMap::new();
    let mut vias = BTreeMap::new();
    for n in 1..=4 {
        let direction = if n % 2 == 1 {
            Direction::Horizontal
        } else {
            Direction::Vertical
        };
        layers.insert(
            format!("M{n}"),
            Layer {
                nominal_nm: 40,
                number: 2 * n - 1,
                datatype: 0,
                material: Material::Conductor {
                    direction,
                    sheet_ohm: 0.08,
                    area_ff_um2: 0.12,
                    edge_ff_um: 0.05,
                },
            },
        );
        if n > 1 {
            let name = format!("V{}{n}", n - 1);
            layers.insert(
                name.clone(),
                Layer {
                    nominal_nm: 40,
                    number: 2 * n - 2,
                    datatype: 0,
                    material: Material::Cut {
                        joins: [format!("M{}", n - 1), format!("M{n}")],
                        ohm: 0.4,
                    },
                },
            );
            vias.insert(format!("VIA{}{n}", n - 1), name);
        }
    }
    Stack { layers, vias }
}
pub fn rules() -> Rules {
    Rules {
        grid_nm: 5,
        layers: stack()
            .layers
            .into_iter()
            .map(|(key, layer)| {
                let enclosure_nm = if matches!(layer.material, Material::Cut { .. }) {
                    10
                } else {
                    0
                };
                (
                    key,
                    Rule {
                        width_nm: 40,
                        spacing_nm: 40,
                        enclosure_nm,
                    },
                )
            })
            .collect(),
    }
}
pub fn cells() -> Library {
    let mut cells = BTreeMap::new();
    for (function, name, width_nm) in [
        (Function::And, "AND2", 1200),
        (Function::Or, "OR2", 1200),
        (Function::Xor, "XOR2", 1800),
        (Function::Dff, "DFF", 4800),
    ] {
        let ff = function == Function::Dff;
        cells.insert(
            function,
            Cell {
                name: name.into(),
                inputs: if ff {
                    ["D".into(), "CK".into()]
                } else {
                    ["A".into(), "B".into()]
                },
                output: if ff { "Q" } else { "Y" }.into(),
                width_nm,
                height_nm: 1200,
                delay_ps: 100.,
                setup_ps: if ff { 12. } else { 0. },
                capacitance_ff: 1.,
                leakage_nw: 3.,
            },
        );
    }
    Library {
        site: "row1".into(),
        cells,
    }
}
#[derive(Default)]
struct Builder(BTreeMap<String, Transistor>);
impl Builder {
    fn mos(&mut self, ch: Channel, g: &str, s: &str, d: &str) {
        let (name, body, w) = match ch {
            Channel::N => ("n", "VSS", 120),
            Channel::P => ("p", "VDD", 240),
        };
        self.0.insert(
            format!("{name}{}", self.0.len()),
            Transistor {
                model: name.into(),
                gate: g.into(),
                source: s.into(),
                drain: d.into(),
                body: body.into(),
                width_nm: w,
                length_nm: 50,
            },
        );
    }
    fn inv(&mut self, a: &str, y: &str) {
        self.mos(Channel::P, a, "VDD", y);
        self.mos(Channel::N, a, "VSS", y);
    }
    fn pass(&mut self, on: &str, off: &str, a: &str, y: &str) {
        self.mos(Channel::N, on, a, y);
        self.mos(Channel::P, off, a, y);
    }
    fn latch(&mut self, on: &str, off: &str, d: &str, q: &str) {
        let x = format!("{q}_in");
        let y = format!("{q}_bar");
        self.pass(on, off, d, &x);
        self.inv(&x, &y);
        self.inv(&y, q);
        self.pass(off, on, q, &x);
    }
}
pub fn models() -> Models {
    use Channel::*;
    let mut circuits = BTreeMap::new();
    for (name, behavior, inputs, output, width_nm) in [
        ("INV", Behavior::Inverter, vec!["A"], "Y", 600),
        ("CKBUF", Behavior::Buffer, vec!["A"], "Y", 1200),
        ("AND2", Behavior::And, vec!["A", "B"], "Y", 1200),
        ("OR2", Behavior::Or, vec!["A", "B"], "Y", 1200),
        ("XOR2", Behavior::Xor, vec!["A", "B"], "Y", 1800),
        ("DFF", Behavior::Dff, vec!["D", "CK"], "Q", 4800),
    ] {
        let mut b = Builder::default();
        match behavior {
            Behavior::Inverter => b.inv("A", "Y"),
            Behavior::Buffer => {
                b.inv("A", "Z");
                b.inv("Z", "Y")
            }
            Behavior::And => {
                b.mos(P, "A", "VDD", "Z");
                b.mos(P, "B", "VDD", "Z");
                b.mos(N, "A", "VSS", "I");
                b.mos(N, "B", "I", "Z");
                b.inv("Z", "Y")
            }
            Behavior::Or => {
                b.mos(P, "A", "VDD", "I");
                b.mos(P, "B", "I", "Z");
                b.mos(N, "A", "VSS", "Z");
                b.mos(N, "B", "VSS", "Z");
                b.inv("Z", "Y")
            }
            Behavior::Xor => {
                b.inv("A", "AN");
                b.inv("B", "BN");
                b.pass("AN", "A", "B", "Y");
                b.pass("A", "AN", "BN", "Y")
            }
            Behavior::Dff => {
                b.inv("CK", "CKB");
                b.latch("CKB", "CK", "D", "M");
                b.latch("CK", "CKB", "M", "Q")
            }
        }
        circuits.insert(
            name.into(),
            Circuit {
                behavior,
                inputs: inputs.into_iter().map(str::to_owned).collect(),
                output: output.into(),
                width_nm,
                height_nm: 1200,
                transistors: b.0,
            },
        );
    }
    let devices = [("p", P), ("n", N)]
        .into_iter()
        .map(|(name, channel)| {
            (
                name.into(),
                Model {
                    channel,
                    threshold_v: 0.3,
                    on_ohm_um: 800.,
                    gate_ff_um: 1.2,
                    leakage_nw_um: 2.,
                    min_length_nm: 50,
                },
            )
        })
        .collect();
    Models {
        reference_voltage: 1.,
        reference_c: 25.,
        delay_per_k: 0.002,
        leakage_per_k: 0.02,
        devices,
        circuits,
    }
}

pub fn pretty(data: &impl Serialize) -> Result<String, String> {
    serde_json::to_string_pretty(data).map_err(|e| e.to_string())
}
pub fn starter(view: View) -> Result<String, String> {
    match view {
        View::Kit => pretty(&kit()),
        View::Fabrication => pretty(&crate::silicon::submission::Fabrication::default()),
        View::Logic => pretty(&cells()),
        View::Rules => pretty(&rules()),
        View::LayerMap => pretty(&stack()),
        View::Devices => pretty(&models()),
        View::Corner => pretty(&Conditions {
            corner: "typical".into(),
            voltage: 1.,
            temperature_c: 25.,
            process_factor: 1.,
            extraction: "rcx".into(),
        }),
        _ => Ok(String::new()),
    }
}
