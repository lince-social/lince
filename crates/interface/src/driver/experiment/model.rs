//! What one placed part declares electrically, with its parameters resolved and its pins mapped
//! (Ailuros 13, "Compile the chosen hierarchy, parameters and pin mappings into solve groups for
//! `lince-network-solver`.").
//!
//! Three sources, read in this order, and nothing else:
//!
//! | Field | Meaning |
//! | --- | --- |
//! | `Sim.Enable` `0` | The builder left the part out of simulation: its pins stay terminals, it is solved as absent |
//! | `Sim.Device`, `Sim.Type`, `Sim.Params`, `Sim.Pins` | KiCad's simulation model: `R`, `C`, `L` and DC `V` and `I`, its quantity from `Sim.Params` (`r=`, `c=`, `l=`, `dc=`, `ic=`) or else the `Value`, its `+` and `-` ends from `Sim.Pins` (`1=- 2=+` turns a source round) |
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
    /// Nothing the native solver can solve, in the part's own words and why.
    Missing {
        /// What the part declares and what is missing.
        kind: String,
    },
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
///
/// With `Sim.Pins` the map decides, and it must name both ends once and no other model pin.
/// Without it a two-pin part runs from its first pin to its second, KiCad's default.
fn ends(map: Option<&str>, pins: &[String]) -> Result<(String, String), String> {
    let Some(map) = map else {
        return match pins {
            [a, b] => Ok((a.clone(), b.clone())),
            _ => Err(format!(
                "a two-terminal model on {} pins, and no Sim.Pins saying which two are its + and -",
                pins.len()
            )),
        };
    };
    let map = pairs(map, "Sim.Pins")?;
    if let Some((pin, end)) = map.iter().find(|(_, end)| !matches!(end.as_str(), "+" | "-")) {
        return Err(format!(
            "Sim.Pins maps symbol pin {pin} to {end}, which a two-terminal model does not have"
        ));
    }
    let end = |which: &str| -> Result<String, String> {
        let found: Vec<&String> = map
            .iter()
            .filter(|(_, end)| end.as_str() == which)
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
    };
    Ok((end("+")?, end("-")?))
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
        let transistor = fields(&[("Value", "2N3904"), ("Sim.Device", "NPN")]);
        assert!(matches!(
            modelled("Transistor_BJT:2N3904", &transistor, &two(), &plain),
            Modelled::Missing { ref kind } if kind.contains("no model")
        ));
        let off = fields(&[("Value", "1k"), ("Sim.Enable", "0")]);
        assert_eq!(modelled("Device:R", &off, &two(), &plain), Modelled::Excluded);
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
