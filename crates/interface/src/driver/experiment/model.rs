use std::collections::BTreeMap;

use lince_network_solver::Model;
use lince_network_solver::RegulatorLaw;
use lince_network_solver::devices::{Bipolar, Polarity, Thermistor};

use lince_ailuros_project::session::sha256_hex;
use lince_ecad::kicad::component::{MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, MODEL_PROPERTY};
use lince_mixed_signal::behavior::{self, Definition};

use super::circuit::{Declared, declared, value};

const MAX_PAIRS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Modelled {
    Excluded,
    Terminals,
    Native {
        model: Model,
        a: String,
        b: String,
        rated_watts: Option<f64>,
    },
    Characterized {
        device: Characterized,
        ends: Vec<String>,
        supplied: String,
    },
    Behavior {
        definition: Box<Definition>,
        ends: Vec<String>,
        supplied: String,
    },
    Missing {
        kind: String,
    },
}

pub fn linked(
    lib_id: &str,
    fields: &BTreeMap<String, String>,
    pins: &[String],
    models: &BTreeMap<String, Vec<u8>>,
) -> Option<Modelled> {
    let field = |key: &str| {
        fields
            .get(key)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    };
    let link = field(MODEL_PROPERTY)?;
    if field("Sim.Enable")
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "0" | "false" | "no" | "n"))
    {
        return None;
    }
    let missing = |why: String| {
        Some(Modelled::Missing {
            kind: format!("{lib_id} {MODEL_PROPERTY} {link}: {why}"),
        })
    };
    let Some((file, revision)) = link.rsplit_once('#') else {
        return missing("the link names no revision".to_owned());
    };
    let Some(bytes) = models.get(file) else {
        return missing(format!("{file} is not in this project"));
    };
    let definition = match behavior::parse(bytes) {
        Ok(definition) => definition,
        Err(e) => return missing(refused(file, bytes, &e)),
    };
    if definition.revision != revision {
        return missing(format!(
            "the link selects revision {revision}, and {file} holds revision {}",
            definition.revision
        ));
    }
    if let Err(why) = pinned(file, field(MODEL_DIGEST_PROPERTY), bytes) {
        return missing(why);
    }
    if let Err(e) = definition.check(&behavior::Limits::default()) {
        return missing(format!("{file} is refused: {e}"));
    }
    let Some(map) = field(MODEL_PINS_PROPERTY) else {
        return missing(format!("the part states no {MODEL_PINS_PROPERTY}"));
    };
    let mut ends = Vec::new();
    let mut ports = Vec::new();
    for pair in map.split(',') {
        let Some((pin, port)) = pair.split_once('=') else {
            return missing(format!("{MODEL_PINS_PROPERTY} {map:?}: {pair:?} is not pin=port"));
        };
        let (pin, port) = (pin.trim(), port.trim());
        if !pins.iter().any(|p| p == pin) {
            return missing(format!(
                "{MODEL_PINS_PROPERTY} {map:?} names pin {pin}, which the part does not have"
            ));
        }
        ends.push(pin.to_owned());
        ports.push(port);
    }
    if let Err(e) = definition.check_terminals(&ports) {
        return missing(format!("{file} against {MODEL_PINS_PROPERTY} {map}: {e}"));
    }
    let supplied = format!(
        "{lib_id} behavior model {} revision {} ({file}, {MODEL_PINS_PROPERTY} {map})",
        definition.id, definition.revision
    );
    Some(Modelled::Behavior {
        definition: Box::new(definition),
        ends,
        supplied,
    })
}

pub fn pinned(file: &str, digest: Option<&str>, bytes: &[u8]) -> Result<(), String> {
    let held = sha256_hex(bytes);
    match digest.map(str::trim).filter(|d| !d.is_empty()) {
        None => Err(format!(
            "the link pins no digest of {file}; link the model again with Behavior so its bytes \
             are pinned"
        )),
        Some(pinned) if pinned == held => Ok(()),
        Some(pinned) => Err(format!(
            "the link pins {file} at digest {pinned}, and the file now holds digest {held}: it \
             was changed without a new revision, so it is not the model that was chosen"
        )),
    }
}

pub fn refused(file: &str, bytes: &[u8], why: &behavior::Error) -> String {
    match behavior::inspect(bytes) {
        Ok(header) => format!("{file} does not read: {why}; it is kept for inspection: {header}"),
        Err(_) => format!("{file} does not read: {why}"),
    }
}

pub fn modelled(
    lib_id: &str,
    fields: &BTreeMap<String, String>,
    pins: &[String],
    resolve: &dyn Fn(&str) -> Result<String, String>,
) -> Modelled {
    let field = |key: &str| {
        fields
            .get(key)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    };
    if field("Sim.Enable")
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "0" | "false" | "no" | "n"))
    {
        return Modelled::Excluded;
    }
    let written = field("Value").unwrap_or("");
    let stated = match resolve(written) {
        Ok(v) => v,
        Err(why) => {
            return Modelled::Missing {
                kind: format!("{lib_id} {written}: {why}"),
            };
        }
    };
    if let Some(device) = field("Sim.Device") {
        let missing = |why: String| Modelled::Missing {
            kind: format!("{lib_id} Sim.Device {device}: {why}"),
        };
        let params = match field("Sim.Params").map(resolve).transpose() {
            Ok(text) => text.unwrap_or_default(),
            Err(why) => return missing(why),
        };
        let params: BTreeMap<String, String> = match pairs(&params, "Sim.Params") {
            Ok(map) => map
                .into_iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v))
                .collect(),
            Err(why) => return missing(why),
        };
        if let Some(found) = characterized(device, &params, &stated) {
            let supplied = format!(
                "Sim.Device {device} · Sim.Params {}",
                params
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            return match found.and_then(|device| {
                let ends = roles(field("Sim.Pins"), pins, device.terminals())?;
                Ok(Modelled::Characterized {
                    device,
                    ends,
                    supplied,
                })
            }) {
                Ok(modelled) => modelled,
                Err(why) => missing(why),
            };
        }
        let model = match simulated(device, field("Sim.Type"), &params, &stated) {
            Ok(model) => model,
            Err(why) => return missing(why),
        };
        return match ends(field("Sim.Pins"), pins) {
            Ok((a, b)) => Modelled::Native {
                model,
                a,
                b,
                rated_watts: None,
            },
            Err(why) => missing(why),
        };
    }
    if is_lamp(lib_id) {
        return lamp(lib_id, &stated, pins);
    }
    match declared(lib_id, Some(stated.as_str()).filter(|v| !v.trim().is_empty())) {
        Declared::Terminals => Modelled::Terminals,
        Declared::Other { kind } => Modelled::Missing { kind },
        Declared::Native(model) => match ends(field("Sim.Pins"), pins) {
            Ok((a, b)) => Modelled::Native {
                model,
                a,
                b,
                rated_watts: None,
            },
            Err(why) => Modelled::Missing {
                kind: format!("{lib_id} {stated}: {why}"),
            },
        },
    }
}

fn simulated(
    device: &str,
    kind: Option<&str>,
    params: &BTreeMap<String, String>,
    stated: &str,
) -> Result<Model, String> {
    let quantity = |key: &str, unit: &str| -> Result<f64, String> {
        match params.get(key) {
            Some(text) => number(text, unit)
                .ok_or_else(|| format!("Sim.Params {key}={text} is not a quantity in {unit}")),
            None => number(stated, unit).ok_or_else(|| {
                format!("neither Sim.Params {key}= nor the value {stated:?} states it")
            }),
        }
    };
    let initial = |key: &str, unit: &str| -> Result<f64, String> {
        params.get(key).map_or(Ok(0.), |text| {
            number(text, unit)
                .ok_or_else(|| format!("Sim.Params {key}={text} is not a quantity in {unit}"))
        })
    };
    let device = device.to_ascii_uppercase();
    let kind = kind.map(str::to_ascii_uppercase);
    match (device.as_str(), kind.as_deref()) {
        ("R", None) => Ok(Model::Resistor {
            ohms: quantity("r", "Ω")?,
        }),
        ("C", None) => Ok(Model::Capacitor {
            farads: quantity("c", "F")?,
            initial_volts: initial("ic", "V")?,
        }),
        ("L", None) => Ok(Model::Inductor {
            henries: quantity("l", "H")?,
            initial_amps: initial("ic", "A")?,
        }),
        ("V", None | Some("DC")) => Ok(Model::Voltage {
            volts: quantity("dc", "V")?,
        }),
        ("I", None | Some("DC")) => Ok(Model::Current {
            amps: quantity("dc", "A")?,
        }),
        ("SW", None) => {
            let closed = match params.get("state").map(|s| s.to_ascii_lowercase()) {
                Some(state) if state == "closed" || state == "on" => true,
                Some(state) if state == "open" || state == "off" => false,
                Some(state) => {
                    return Err(format!(
                        "Sim.Params state={state} is neither closed nor open"
                    ));
                }
                None => return Err("Sim.Params states no state= (closed or open)".to_owned()),
            };
            let ohms = |key: &str| -> Result<f64, String> {
                let text = params
                    .get(key)
                    .ok_or_else(|| format!("Sim.Params states no {key}="))?;
                number(text, "Ω").ok_or_else(|| format!("Sim.Params {key}={text} is not ohms"))
            };
            Ok(Model::Switch {
                closed,
                on_ohms: ohms("ron")?,
                off_ohms: ohms("roff")?,
            })
        }
        ("V" | "I", Some(other)) => Err(format!(
            "a {other} source varies in time; this compilation solves DC sources and leaves the \
             waveform to a transient study"
        )),
        (_, Some(other)) => Err(format!(
            "Sim.Type {other} has no equations in the native solver; it is never replaced by an \
             ideal element"
        )),
        (_, None) => Err(
            "the native solver has no model for this device; it is never replaced by an ideal \
             element"
                .to_owned(),
        ),
    }
}

fn ends(map: Option<&str>, pins: &[String]) -> Result<(String, String), String> {
    let ends = roles(map, pins, &["+", "-"])?;
    Ok((ends[0].clone(), ends[1].clone()))
}

fn roles(map: Option<&str>, pins: &[String], wanted: &[&str]) -> Result<Vec<String>, String> {
    let Some(map) = map else {
        return match pins {
            [a, b] if wanted == ["+", "-"] => Ok(vec![a.clone(), b.clone()]),
            _ => Err(format!(
                "{} pins and no Sim.Pins saying which is each of the model's {}",
                pins.len(),
                wanted.join(", ")
            )),
        };
    };
    let map = pairs(map, "Sim.Pins")?;
    if let Some((pin, end)) = map.iter().find(|(_, end)| !wanted.contains(&end.as_str())) {
        return Err(format!(
            "Sim.Pins maps symbol pin {pin} to {end}, which the model ({}) does not have",
            wanted.join(", ")
        ));
    }
    wanted
        .iter()
        .map(|which| {
            let found: Vec<&String> = map
                .iter()
                .filter(|(_, end)| end.as_str() == *which)
                .map(|(pin, _)| pin)
                .collect();
            match found.as_slice() {
                [pin] if pins.contains(pin) => Ok((*pin).clone()),
                [pin] => Err(format!(
                    "Sim.Pins maps symbol pin {pin}, which the symbol does not have"
                )),
                [] => Err(format!("Sim.Pins maps no symbol pin to the model's {which}")),
                _ => Err(format!(
                    "Sim.Pins maps more than one symbol pin to the model's {which}"
                )),
            }
        })
        .collect()
}

fn characterized(
    device: &str,
    params: &BTreeMap<String, String>,
    stated: &str,
) -> Option<Result<Characterized, String>> {
    let need = |key: &str, unit: &str| -> Result<f64, String> {
        let text = params
            .get(key)
            .ok_or_else(|| format!("Sim.Params states no {key}="))?;
        number(text, unit).ok_or_else(|| format!("Sim.Params {key}={text} is not a quantity"))
    };
    let given = |key: &str, unit: &str, default: f64| -> Result<f64, String> {
        match params.get(key) {
            None => Ok(default),
            Some(_) => need(key, unit),
        }
    };
    let upper = device.to_ascii_uppercase();
    let read = || -> Result<Characterized, String> {
        Ok(match upper.as_str() {
            "D" => {
                let emission = given("n", "", 1.)?;
                let breakdown_volts = params.get("bv").map(|_| need("bv", "V")).transpose()?;
                if breakdown_volts.is_some() && emission != 1. {
                    return Err(format!(
                        "a zener's breakdown is solved with emission coefficient 1, and \
                         Sim.Params states n={emission}"
                    ));
                }
                Characterized::Diode {
                    saturation_amps: need("is", "A")?,
                    emission,
                    breakdown_volts,
                }
            }
            "NPN" | "PNP" => Characterized::Bipolar {
                polarity: if upper == "NPN" {
                    Polarity::Npn
                } else {
                    Polarity::Pnp
                },
                params: Bipolar {
                    saturation_amps: need("is", "A")?,
                    forward_beta: need("bf", "")?,
                    reverse_beta: given("br", "", 1.)?,
                },
            },
            "NTC" => Characterized::Thermistor(Thermistor {
                r0_ohms: match params.get("r0") {
                    Some(_) => need("r0", "Ω")?,
                    None => number(stated, "Ω").ok_or_else(|| {
                        format!("neither Sim.Params r0= nor the value {stated:?} states R0")
                    })?,
                },
                t0_kelvin: need("t0", "K")?,
                beta_kelvin: need("b", "K")?,
            }),
            "MOTOR" => Characterized::Motor {
                ohms: need("r", "Ω")?,
                henries: given("l", "H", 0.)?,
                newton_metres_per_amp: need("k", "")?,
                kg_m2: need("j", "")?,
                viscous_nm_s: given("b", "", 0.)?,
            },
            "VREG" => {
                let line = given("line", "", 0.)?;
                let volts = need("vout", "V")?;
                let at_input_volts = match params.get("vin") {
                    Some(_) => need("vin", "V")?,
                    None if line == 0. => volts,
                    None => {
                        return Err("line regulation is a slope about a stated input: \
                                    Sim.Params states line= and no vin="
                            .to_owned());
                    }
                };
                let law = RegulatorLaw {
                    volts,
                    at_input_volts,
                    line,
                    load_ohms: given("load", "Ω", 0.)?,
                    dropout_volts: need("dropout", "V")?,
                    limit_amps: need("ilim", "A")?,
                };
                let quiescent_amps = need("iq", "A")?;
                let admissible = law.load_ohms >= 0.
                    && law.dropout_volts >= 0.
                    && law.limit_amps > 0.
                    && quiescent_amps >= 0.;
                if !admissible {
                    return Err("a regulator's load=, dropout= and iq= are at least zero and its \
                                ilim= is above zero"
                        .to_owned());
                }
                Characterized::Regulator {
                    law,
                    quiescent_amps,
                }
            }
            "F" => Characterized::Controlled {
                control: params
                    .get("control")
                    .cloned()
                    .ok_or("Sim.Params states no control= (the voltage source it senses)")?,
                gain: need("gain", "")?,
            },
            _ => unreachable!("only the devices listed reach here"),
        })
    };
    matches!(
        upper.as_str(),
        "D" | "NPN" | "PNP" | "NTC" | "MOTOR" | "VREG" | "F"
    )
    .then(read)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Characterized {
    Diode {
        saturation_amps: f64,
        emission: f64,
        breakdown_volts: Option<f64>,
    },
    Bipolar {
        polarity: Polarity,
        params: Bipolar,
    },
    Thermistor(Thermistor),
    Motor {
        ohms: f64,
        henries: f64,
        newton_metres_per_amp: f64,
        kg_m2: f64,
        viscous_nm_s: f64,
    },
    Regulator {
        law: RegulatorLaw,
        quiescent_amps: f64,
    },
    Controlled {
        control: String,
        gain: f64,
    },
}

impl Characterized {
    pub fn terminals(&self) -> &'static [&'static str] {
        match self {
            Characterized::Diode { .. } => &["A", "K"],
            Characterized::Bipolar { .. } => &["C", "B", "E"],
            Characterized::Regulator { .. } => &["IN", "GND", "OUT"],
            _ => &["+", "-"],
        }
    }

    pub fn assumptions(&self) -> Vec<&'static str> {
        use lince_network_solver::devices::{
            REGULATOR_ASSUMPTIONS, THERMISTOR_ASSUMPTIONS, TRANSISTOR_ASSUMPTIONS,
            ZENER_ASSUMPTIONS,
        };
        match self {
            Characterized::Diode {
                breakdown_volts: Some(_),
                ..
            } => ZENER_ASSUMPTIONS.to_vec(),
            Characterized::Diode { .. } => vec![
                "ideal junction: IS·(e^(V/(N·kT/q)) − 1), no series resistance, no junction \
                 capacitance, no breakdown",
                "IS is taken as given at the stated temperature; only kT/q follows it",
            ],
            Characterized::Bipolar { .. } => TRANSISTOR_ASSUMPTIONS.to_vec(),
            Characterized::Thermistor(_) => THERMISTOR_ASSUMPTIONS.to_vec(),
            Characterized::Regulator { .. } => REGULATOR_ASSUMPTIONS.to_vec(),
            Characterized::Motor { .. } => vec![
                "linear brushed motor: winding resistance and inductance in series with a back \
                 EMF k·ω; one rigid shaft with viscous friction and no other load torque",
                "the shaft starts at rest; no brush drop, no magnetic saturation, no cogging, \
                 no winding heating",
            ],
            Characterized::Controlled { .. } => {
                vec!["an ideal current-controlled current source: no input resistance, no limit"]
            }
        }
    }
}

fn pairs(text: &str, what: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for pair in text.split_whitespace() {
        let (from, to) = pair
            .split_once('=')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            .ok_or_else(|| format!("{what} entry {pair:?} is not name=value"))?;
        if map.insert(from.to_owned(), to.to_owned()).is_some() {
            return Err(format!("{what} states {from} twice"));
        }
        if map.len() > MAX_PAIRS {
            return Err(format!("{what} is longer than {MAX_PAIRS} entries"));
        }
    }
    Ok(map)
}

pub fn number(text: &str, unit: &str) -> Option<f64> {
    let text = text.trim();
    value(text.strip_suffix(unit).unwrap_or(text))
}

fn is_lamp(lib_id: &str) -> bool {
    let bare = lib_id
        .rsplit(':')
        .next()
        .unwrap_or(lib_id)
        .trim()
        .to_ascii_lowercase();
    bare == "lamp" || bare.starts_with("lamp_")
}

fn lamp(lib_id: &str, stated: &str, pins: &[String]) -> Modelled {
    let (mut volts, mut watts) = (None, None);
    for token in stated.split_whitespace() {
        if let Some(v) = number(token, "V").filter(|_| token.ends_with('V')) {
            volts = Some(v);
        } else if let Some(w) = number(token, "W").filter(|_| token.ends_with('W')) {
            watts = Some(w);
        }
    }
    match (volts, watts, pins) {
        (Some(v), Some(w), [a, b]) if v > 0. && w > 0. => Modelled::Native {
            model: Model::Resistor { ohms: v * v / w },
            a: a.clone(),
            b: b.clone(),
            rated_watts: Some(w),
        },
        (_, _, [_, _]) => Modelled::Missing {
            kind: format!(
                "{lib_id} {stated}: a lamp is solved at its rating, written as volts and watts \
                 such as 5V 0.25W"
            ),
        },
        _ => Modelled::Missing {
            kind: format!("{lib_id}: a lamp on {} pins", pins.len()),
        },
    }
}

pub fn brightness(watts: f64, rated_watts: f64) -> f64 {
    if watts < 1e-9 || rated_watts <= 0. {
        0.
    } else {
        (watts / rated_watts).clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn two() -> Vec<String> {
        vec!["1".to_owned(), "2".to_owned()]
    }

    fn plain(text: &str) -> Result<String, String> {
        Ok(text.to_owned())
    }

    #[test]
    fn a_pin_map_decides_the_ends_and_a_bad_one_is_reported() {
        let source = fields(&[
            ("Value", "V"),
            ("Sim.Device", "V"),
            ("Sim.Type", "DC"),
            ("Sim.Params", "dc=5"),
            ("Sim.Pins", "1=- 2=+"),
        ]);
        assert_eq!(
            modelled("Simulation_SPICE:VDC", &source, &two(), &plain),
            Modelled::Native {
                model: Model::Voltage { volts: 5. },
                a: "2".to_owned(),
                b: "1".to_owned(),
                rated_watts: None,
            }
        );
        for map in ["1=+ 2=K", "1=+", "1=+ 3=-"] {
            let mut bad = source.clone();
            bad.insert("Sim.Pins".to_owned(), map.to_owned());
            assert!(
                matches!(
                    modelled("Simulation_SPICE:VDC", &bad, &two(), &plain),
                    Modelled::Missing { ref kind } if kind.contains("Sim.Pins")
                ),
                "{map}"
            );
        }
    }

    #[test]
    fn parameters_state_the_quantity_and_a_missing_model_is_said() {
        let capacitor = fields(&[
            ("Value", "C"),
            ("Sim.Device", "C"),
            ("Sim.Params", "c=1u ic=2"),
        ]);
        assert_eq!(
            modelled("Device:C", &capacitor, &two(), &plain),
            Modelled::Native {
                model: Model::Capacitor {
                    farads: 1e-6,
                    initial_volts: 2.
                },
                a: "1".to_owned(),
                b: "2".to_owned(),
                rated_watts: None,
            }
        );
        let sine = fields(&[
            ("Value", "V"),
            ("Sim.Device", "V"),
            ("Sim.Type", "SIN"),
            ("Sim.Params", "dc=0 ampl=1 f=1k"),
        ]);
        assert!(matches!(
            modelled("Simulation_SPICE:VSIN", &sine, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("varies in time")
        ));
        let mosfet = fields(&[("Value", "2N7000"), ("Sim.Device", "NMOS")]);
        assert!(matches!(
            modelled("Transistor_FET:2N7000", &mosfet, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("no model")
        ));
        let transistor = fields(&[("Value", "2N3904"), ("Sim.Device", "NPN")]);
        assert!(matches!(
            modelled("Transistor_BJT:2N3904", &transistor, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("is=")
        ));
        let off = fields(&[("Value", "1k"), ("Sim.Enable", "0")]);
        assert_eq!(modelled("Device:R", &off, &two(), &plain), Modelled::Excluded);
    }

    #[test]
    fn characterized_devices_keep_their_supplied_parameters_and_pins() {
        let three = vec!["1".to_owned(), "2".to_owned(), "3".to_owned()];
        let npn = fields(&[
            ("Value", "2N3904"),
            ("Sim.Device", "NPN"),
            ("Sim.Params", "is=1e-14 bf=200"),
            ("Sim.Pins", "1=E 2=B 3=C"),
        ]);
        assert_eq!(
            modelled("Transistor_BJT:2N3904", &npn, &three, &plain),
            Modelled::Characterized {
                device: Characterized::Bipolar {
                    polarity: Polarity::Npn,
                    params: Bipolar {
                        saturation_amps: 1e-14,
                        forward_beta: 200.,
                        reverse_beta: 1.,
                    },
                },
                ends: vec!["3".to_owned(), "2".to_owned(), "1".to_owned()],
                supplied: "Sim.Device NPN · Sim.Params bf=200 is=1e-14".to_owned(),
            }
        );
        let diode = fields(&[("Value", "1N4148"), ("Sim.Device", "D"), ("Sim.Params", "is=1n")]);
        assert!(matches!(
            modelled("Device:D", &diode, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("Sim.Pins")
        ));
        let zener = fields(&[
            ("Value", "BZX84C5V1"),
            ("Sim.Device", "D"),
            ("Sim.Params", "is=1p bv=5.1 n=2"),
            ("Sim.Pins", "1=K 2=A"),
        ]);
        assert!(matches!(
            modelled("Device:D_Zener", &zener, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("emission coefficient 1")
        ));
        let motor = fields(&[
            ("Value", "M"),
            ("Sim.Device", "MOTOR"),
            ("Sim.Params", "r=2 k=0.1 j=0.003 b=0.002"),
            ("Sim.Pins", "1=+ 2=-"),
        ]);
        let Modelled::Characterized { device, ends, .. } =
            modelled("Motor:Motor_DC", &motor, &two(), &plain)
        else {
            panic!("the motor is characterized");
        };
        assert_eq!(ends, two());
        assert_eq!(
            device,
            Characterized::Motor {
                ohms: 2.,
                henries: 0.,
                newton_metres_per_amp: 0.1,
                kg_m2: 3e-3,
                viscous_nm_s: 2e-3,
            }
        );
    }

    #[test]
    fn a_lamp_is_solved_at_its_rating() {
        let lamp = fields(&[("Value", "5V 0.25W")]);
        assert_eq!(
            modelled("Device:Lamp", &lamp, &two(), &plain),
            Modelled::Native {
                model: Model::Resistor { ohms: 100. },
                a: "1".to_owned(),
                b: "2".to_owned(),
                rated_watts: Some(0.25),
            }
        );
        let unrated = fields(&[("Value", "Lamp")]);
        assert!(matches!(
            modelled("Device:Lamp", &unrated, &two(), &plain),
            Modelled::Missing { .. }
        ));
        assert_eq!(brightness(0.25, 0.25), 1.);
        assert_eq!(brightness(0.0625, 0.25), 0.25);
        assert_eq!(brightness(0., 0.25), 0.);
    }
}
