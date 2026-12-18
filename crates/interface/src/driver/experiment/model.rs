//! What one placed part declares electrically, with its parameters resolved and its pins mapped
//! (Ailuros 13, "Compile the chosen hierarchy, parameters and pin mappings into solve groups for
//! `lince-network-solver`.").
//!
//! Four sources, read in this order, and nothing else:
//!
//! | Field | Meaning |
//! | --- | --- |
//! | `Sim.Enable` `0` | The builder left the part out of simulation: its pins stay terminals, it is solved as absent |
//! | `Ailuros Model`, `Ailuros Model Pins` | The `ailuros.behavior/1` model the part links through the public authoring path (New component → Behavior → Publish revision), read from the project, checked, and its declared ports matched against the variant's own terminal map ([`linked`]); expanded per occurrence by [`super::checked::Checked::at`] |
//! | `Sim.Device`, `Sim.Type`, `Sim.Params`, `Sim.Pins` | KiCad's simulation model: `R`, `C`, `L`, DC `V` and `I` and `SW`, its quantity from `Sim.Params` (`r=`, `c=`, `l=`, `dc=`, `ic=`; `state=`, `ron=`, `roff=`) or else the `Value`, its `+` and `-` ends from `Sim.Pins` (`1=- 2=+` turns a source round); and the characterized devices of [`characterized`] — diode and zener regulator, bipolar transistor, NTC sensor, brushed motor, current-controlled source — each on the terminals its `Sim.Pins` names |
//! | The symbol and its `Value` | [`declared`]: the project's device table, a lamp at its rating, a connector as terminals alone |
//!
//! `${NAME}` in a `Value` or in `Sim.Params` is resolved first, by the hierarchy
//! ([`super::hierarchy::Hierarchy::substitute`]). A device the native solver has no equations for,
//! a quantity nobody stated, a time-varying source, or a pin map that does not name both ends is
//! [`Modelled::Missing`], reported at the part; nothing is replaced by an ideal element.
//!
//! **A lamp is solved at its rating.** A `Lamp` symbol's `Value` states its rated volts and watts
//! (`5V 0.25W`); it is the hot resistance V²/P, and its brightness is its power against the rated
//! power, clamped to one — the rule the powered lamp bench (`lince_ecad::powered::Lamp`) reads.

use std::collections::BTreeMap;

use lince_network_solver::Model;
use lince_network_solver::RegulatorLaw;
use lince_network_solver::devices::{Bipolar, Polarity, Thermistor};

use lince_ailuros_project::session::sha256_hex;
use lince_ecad::kicad::component::{MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, MODEL_PROPERTY};
use lince_mixed_signal::behavior::{self, Definition};

use super::circuit::{Declared, declared, value};

/// The longest `Sim.Pins` or `Sim.Params` read.
const MAX_PAIRS: usize = 64;

/// What one placed part declares, its parameters resolved and its pins mapped.
#[derive(Clone, Debug, PartialEq)]
pub enum Modelled {
    /// Left out of simulation (`Sim.Enable` is `0`): its pins stay terminals.
    Excluded,
    /// Terminal identity and nothing to solve: a connector, a test point.
    Terminals,
    /// One native element between the symbol pins `a` (its `+`) and `b`.
    Native {
        /// The element's model.
        model: Model,
        /// The symbol pin that is the element's `a` end.
        a: String,
        /// The symbol pin that is the element's `b` end.
        b: String,
        /// A lamp's rated power, watts.
        rated_watts: Option<f64>,
    },
    /// A characterized device: several elements, or a value that follows the study's conditions.
    /// `ends` are its symbol pins in the order of the device's own terminals
    /// ([`Characterized::terminals`]).
    Characterized {
        /// The device and its parameters as supplied.
        device: Characterized,
        /// The symbol pin of each of the device's terminals.
        ends: Vec<String>,
        /// The model as the part supplies it, its parameters resolved: kept with every study
        /// that solves it.
        supplied: String,
    },
    /// A linked `ailuros.behavior/1` model, checked and its ports matched to the symbol's pins:
    /// `ends` are the symbol pins of its declared ports, in the model's order.
    Behavior {
        definition: Box<Definition>,
        ends: Vec<String>,
        /// The model as the part links it.
        supplied: String,
    },
    /// Nothing the native solver can solve, in the part's own words and why.
    Missing {
        /// What the part declares and what is missing.
        kind: String,
    },
}

/// The behavior model a placed part links (`Ailuros Model` = `<file>#<revision>`, with
/// `Ailuros Model Pins` = `1=A,2=K`), read from `models` (the project's model files by path), or
/// `None` when the part links none or is left out of simulation ([`modelled`] then decides).
///
/// A link that names no revision or another revision, a file the project does not hold, a model
/// the reader or its checks refuse, a part that pins no digest (`Ailuros Model Digest`) or pins
/// other bytes than the file now holds, a map naming a pin the part does not have, or ports in
/// another order than the model declares, is [`Modelled::Missing`] with the reason: nothing else
/// stands in for the model the part chose. A model the reader refuses is said with the header it
/// states ([`refused`]), so an unsupported version stays inspectable. A model with a trigger is linked like any other: its drive is
/// lowered with the part ([`super::checked::Checked::triggers`]) and switched by the run that
/// attaches it.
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

/// Whether `bytes`, the model file `file` holds now, are the bytes a link pinned by `digest`
/// (lowercase hexadecimal SHA-256, the package manifest's digest of the member). A link that pins
/// nothing, or pins other bytes, is refused by name: an edit that keeps the revision is not the
/// model that was chosen.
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

/// A model file the reader refuses, said with the header it states when it has one: `<file> does
/// not read: <why>; it is kept for inspection: schema …, model … revision …, interface …,
/// evaluator …`.
pub fn refused(file: &str, bytes: &[u8], why: &behavior::Error) -> String {
    match behavior::inspect(bytes) {
        Ok(header) => format!("{file} does not read: {why}; it is kept for inspection: {header}"),
        Err(_) => format!("{file} does not read: {why}"),
    }
}

/// What a placed part declares. `fields` holds its properties (the library's beneath the
/// placement's own); `pins` its pin numbers in order; `resolve` substitutes its parameters.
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

/// The model KiCad's `Sim.Device` and `Sim.Type` name, its quantity from `params` or else the
/// stated value.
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

/// Which symbol pins are the element's `+` (`a`) and `-` (`b`) ends.
fn ends(map: Option<&str>, pins: &[String]) -> Result<(String, String), String> {
    let ends = roles(map, pins, &["+", "-"])?;
    Ok((ends[0].clone(), ends[1].clone()))
}

/// The symbol pin of each of a model's terminals `wanted`, in that order.
///
/// With `Sim.Pins` the map decides: it must name each terminal once, on a pin the symbol has,
/// and no terminal the model lacks. Without it only a two-pin part with a `+` and `-` model is
/// read, from its first pin to its second, KiCad's default; a polarized or many-terminal device
/// needs its map.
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

/// The devices `Sim.Device` names that the native solver builds from several elements or
/// evaluates at the study's conditions; `None` for any other device.
///
/// | `Sim.Device` | Device | `Sim.Params` | Terminals |
/// | --- | --- | --- | --- |
/// | `D` | junction diode; with `bv=` a zener, the shunt regulator | `is=` (A), `n=` (1 when unstated, SPICE's default), `bv=` (V) | `A`, `K` |
/// | `NPN`, `PNP` | Ebers–Moll transistor | `is=` (A), `bf=`, `br=` (1 when unstated, SPICE's default) | `C`, `B`, `E` |
/// | `NTC` | NTC thermistor, the temperature sensor | `r0=` (Ω, else the value), `t0=` (K), `b=` (K) | `+`, `-` |
/// | `MOTOR` | brushed DC motor turning a viscous load | `r=` (Ω), `l=` (H, none when unstated), `k=` (N·m/A, the same number in V·s/rad), `j=` (kg·m²), `b=` (N·m·s/rad, none when unstated) | `+`, `-` |
/// | `VREG` | three-terminal linear regulator | `vout=` (V, at `vin=` and no load), `vin=` (V; needed with `line=`), `line=` (V/V, none when unstated), `load=` (Ω, none when unstated), `dropout=` (V), `iq=` (A, the quiescent current), `ilim=` (A, the current limit) | `IN`, `GND`, `OUT` |
/// | `F` | current-controlled current source | `gain=`, `control=` (the designator of the voltage source it senses) | `+`, `-` |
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

/// A device the native solver builds from several elements, or one whose value follows the
/// study's conditions (temperature, shaft speed).
#[derive(Clone, Debug, PartialEq)]
pub enum Characterized {
    /// A junction diode from `A` to `K`: IS at the stated temperature and emission coefficient
    /// N; with a breakdown voltage, a zener — the shunt regulator.
    Diode {
        /// IS, amperes.
        saturation_amps: f64,
        /// N.
        emission: f64,
        /// The reverse breakdown, volts.
        breakdown_volts: Option<f64>,
    },
    /// An Ebers–Moll bipolar transistor on `C`, `B`, `E`.
    Bipolar {
        /// NPN or PNP.
        polarity: Polarity,
        /// IS, BF and BR.
        params: Bipolar,
    },
    /// An NTC thermistor, the temperature sensor, from `+` to `-`.
    Thermistor(Thermistor),
    /// A brushed DC motor from `+` to `-` turning a rigid shaft against viscous friction: its
    /// winding resistance and inductance in series with the back EMF k·ω. The shaft is its
    /// electrical equivalent, solved with the circuit: k·ω is the voltage across a capacitance
    /// J/k² (the inertia) in parallel with a resistance k²/b (the friction), since
    /// J·dω/dt = k·i − b·ω.
    Motor {
        /// Winding resistance, ohms.
        ohms: f64,
        /// Winding inductance, henries; none when zero.
        henries: f64,
        /// Torque constant k, N·m/A, equal to the back-EMF constant in V·s/rad.
        newton_metres_per_amp: f64,
        /// Rotor and load inertia J, kg·m².
        kg_m2: f64,
        /// Viscous friction b, N·m·s/rad; none when zero.
        viscous_nm_s: f64,
    },
    /// A three-terminal linear regulator on `IN`, `GND` and `OUT`: regulated with its line and
    /// load slopes, in dropout, or at its current limit, drawing its quiescent current as well.
    Regulator {
        /// Its law as supplied.
        law: RegulatorLaw,
        /// The quiescent current, amperes, from `IN` to `GND`.
        quiescent_amps: f64,
    },
    /// A current-controlled current source from `+` to `-`: `gain` times the current of the
    /// voltage source designated `control`.
    Controlled {
        /// The controlling voltage source's designator.
        control: String,
        /// The current gain.
        gain: f64,
    },
}

impl Characterized {
    /// The device's own terminals, in the order `Modelled::Characterized` gives their pins.
    pub fn terminals(&self) -> &'static [&'static str] {
        match self {
            Characterized::Diode { .. } => &["A", "K"],
            Characterized::Bipolar { .. } => &["C", "B", "E"],
            Characterized::Regulator { .. } => &["IN", "GND", "OUT"],
            _ => &["+", "-"],
        }
    }

    /// What the device leaves out, said with every study that solves it.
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

/// `a=b c=d` pairs, as KiCad writes `Sim.Pins` and `Sim.Params`.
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

/// A quantity as the value field writes it, with or without its unit: `5`, `5V`, `1k`, `1kΩ`.
pub fn number(text: &str, unit: &str) -> Option<f64> {
    let text = text.trim();
    value(text.strip_suffix(unit).unwrap_or(text))
}

/// Whether a symbol is a lamp: `Lamp`, or `Lamp_…`, in any library.
fn is_lamp(lib_id: &str) -> bool {
    let bare = lib_id
        .rsplit(':')
        .next()
        .unwrap_or(lib_id)
        .trim()
        .to_ascii_lowercase();
    bare == "lamp" || bare.starts_with("lamp_")
}

/// A lamp at its rating: `5V 0.25W` is 100 Ω rated 0.25 W.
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

/// A lamp's brightness: its power against its rated power, from zero to one.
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

    /// `Sim.Pins` decides which pin is `+`: `1=- 2=+` turns a 5 V source round, and a map that
    /// names a model pin a two-terminal model lacks, or misses an end, is no model at all.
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

    /// `Sim.Params` states the quantity; a time-varying source and an unknown device are said,
    /// never replaced.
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

    /// A characterized device is read with its parameters as supplied and its pins as mapped; a
    /// polarized device with no pin map, and a zener with an emission coefficient other than 1,
    /// are said rather than guessed.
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

    /// A lamp at 5 V 0.25 W is 100 Ω, the powered lamp's load, and its brightness is its power
    /// against 0.25 W.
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
