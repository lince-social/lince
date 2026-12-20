//! Electrical rules on the root sheet as it changes (10, "Run electrical rules as the design
//! changes. Explain missing supply or return paths, incompatible pin roles, voltage domains,
//! conflicting drivers and missing pull-ups. Attach each finding to its pins and show the basis
//! for any exception. Recheck when a substituted part changes the limits.").
//!
//! Every net of the sheet's own connectivity ([`SheetFile::graph`]) is read with each terminal's
//! KiCad electrical role from its symbol. The rules:
//!
//! - **conflicting drivers**: two or more `output` or `power_out` pins on one net, or an output
//!   on a net a voltage source holds;
//! - **missing supply**: a `power_in` pin on a net nothing supplies — no `power_out` pin and no
//!   voltage source (a part whose `Sim.Device` is `V`);
//! - **missing return path**: a part with `power_in` pins none of which reaches a return net
//!   (`GND`, `RET`, `0`, `VSS`, or the negative side of a source);
//! - **incompatible pin roles**: an `input` with nothing that can drive it, or a `no_connect`
//!   pin wired to others;
//! - **missing pull-up**: an `open_collector` net with no passive part and no driver;
//! - **voltage domains**: one net carrying two supply names of different voltages (`+5V` and
//!   `+3V3`), or a supply above the `Ailuros Max Volts` property of a part on it — so a
//!   substituted part with another limit is rechecked on the next change.
//!
//! A part's `Ailuros ERC Exception` property excuses its pins: the finding stays listed with that
//! basis, never silently dropped.

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::kicad::sheet::{PinId, SheetFile};
use lince_ecad::kicad::symbol::ElectricalType;

/// One terminal as the rules read it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pin {
    /// `U1.3`.
    pub(crate) name: String,
    /// `U1`.
    pub(crate) part: String,
    pub(crate) role: ElectricalType,
    /// The part is a voltage source by its simulation model; `Some(true)` on its positive pin.
    pub(crate) source: Option<bool>,
    /// The part's `Ailuros Max Volts`.
    pub(crate) max_volts: Option<f64>,
    /// The part's `Ailuros ERC Exception`: the basis on which its findings are excused.
    pub(crate) exception: Option<String>,
}

/// One net: its names and its terminals.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Net {
    pub(crate) names: BTreeSet<String>,
    pub(crate) pins: Vec<Pin>,
}

/// One finding, attached to its pins.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Finding {
    pub(crate) rule: &'static str,
    pub(crate) pins: Vec<String>,
    pub(crate) why: String,
    /// The recorded basis when every pin it names is excused.
    pub(crate) excused: Option<String>,
}

/// The voltage a supply net's name states: `+5V` 5, `+3V3` 3.3, `12V` 12.
pub(crate) fn supply_volts(name: &str) -> Option<f64> {
    let n = name.rsplit('/').next()?.trim().trim_start_matches('+');
    let (whole, rest) = n.split_once(['V', 'v'])?;
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    format!("{whole}.{}", if rest.is_empty() { "0" } else { rest })
        .parse()
        .ok()
}

/// Whether a net name names a return.
fn is_return(name: &str) -> bool {
    matches!(
        name.rsplit('/').next().unwrap_or_default().trim().to_ascii_uppercase().as_str(),
        "GND" | "RET" | "0" | "VSS" | "GNDA" | "GNDD" | "AGND" | "DGND"
    )
}

fn finding(rule: &'static str, pins: &[&Pin], why: String) -> Finding {
    let bases: BTreeSet<&str> = pins.iter().filter_map(|p| p.exception.as_deref()).collect();
    let excused = (!pins.is_empty() && pins.iter().all(|p| p.exception.is_some()))
        .then(|| bases.into_iter().collect::<Vec<_>>().join("; "));
    Finding {
        rule,
        pins: pins.iter().map(|p| p.name.clone()).collect(),
        why,
        excused,
    }
}

/// The rules over `nets`.
pub(crate) fn check(nets: &[Net]) -> Vec<Finding> {
    use ElectricalType as E;
    let mut out = Vec::new();
    let returns: BTreeSet<usize> = nets
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            n.names.iter().any(|name| is_return(name))
                || n.pins.iter().any(|p| p.source == Some(false))
        })
        .map(|(i, _)| i)
        .collect();
    for (index, net) in nets.iter().enumerate() {
        let label = if net.names.is_empty() {
            "an unnamed net".to_owned()
        } else {
            net.names.iter().cloned().collect::<Vec<_>>().join("/")
        };
        let of = |roles: &[E]| -> Vec<&Pin> {
            net.pins.iter().filter(|p| roles.contains(&p.role)).collect()
        };
        let sources: Vec<&Pin> = net.pins.iter().filter(|p| p.source == Some(true)).collect();
        let drivers = of(&[E::Output, E::PowerOut]);
        if drivers.len() >= 2 {
            out.push(finding(
                "conflicting drivers",
                &drivers,
                format!("{} outputs drive {label} at once", drivers.len()),
            ));
        }
        let outputs = of(&[E::Output]);
        if !outputs.is_empty() && !sources.is_empty() {
            let both: Vec<&Pin> = outputs.iter().chain(&sources).copied().collect();
            out.push(finding(
                "conflicting drivers",
                &both,
                format!("an output drives {label}, which a voltage source holds"),
            ));
        }
        let powered = of(&[E::PowerIn]);
        // A return carries no supply: a `power_in` ground pin is what it should be.
        if !powered.is_empty()
            && !returns.contains(&index)
            && of(&[E::PowerOut]).is_empty()
            && sources.is_empty()
        {
            out.push(finding(
                "missing supply",
                &powered,
                format!("nothing supplies {label}: no power output and no voltage source"),
            ));
        }
        let inputs = of(&[E::Input]);
        let can_drive = net.pins.iter().any(|p| {
            p.source.is_some()
                || !matches!(p.role, E::Input | E::NoConnect | E::PowerIn)
        });
        if !inputs.is_empty() && !can_drive {
            out.push(finding(
                "incompatible pin roles",
                &inputs,
                format!("{label} has inputs and nothing that can drive them"),
            ));
        }
        let unconnectable = of(&[E::NoConnect]);
        if !unconnectable.is_empty() && net.pins.len() > 1 {
            out.push(finding(
                "incompatible pin roles",
                &unconnectable,
                format!("a no-connect pin is wired to {label}"),
            ));
        }
        let open = of(&[E::OpenCollector]);
        if !open.is_empty()
            && of(&[E::Passive]).is_empty()
            && of(&[E::Output, E::PowerOut]).is_empty()
            && sources.is_empty()
        {
            out.push(finding(
                "missing pull-up",
                &open,
                format!("{label} has open-collector pins and no pull-up"),
            ));
        }
        let volts: BTreeSet<String> = net
            .names
            .iter()
            .filter_map(|n| supply_volts(n).map(|v| format!("{v} V")))
            .collect();
        if volts.len() >= 2 {
            let all: Vec<&Pin> = net.pins.iter().collect();
            out.push(finding(
                "voltage domains",
                &all,
                format!(
                    "{label} joins supply domains of {}",
                    volts.into_iter().collect::<Vec<_>>().join(" and ")
                ),
            ));
        }
        if let Some(rail) = net.names.iter().filter_map(|n| supply_volts(n)).reduce(f64::max) {
            for pin in net.pins.iter().filter(|p| p.max_volts.is_some_and(|m| rail > m)) {
                out.push(finding(
                    "voltage domains",
                    &[pin],
                    format!(
                        "{} is rated {} V and sits on {label} at {rail} V",
                        pin.part,
                        pin.max_volts.unwrap_or_default()
                    ),
                ));
            }
        }
    }
    // A part that takes power must reach a return.
    let mut parts: BTreeMap<&str, (Vec<&Pin>, bool)> = BTreeMap::new();
    for (i, net) in nets.iter().enumerate() {
        for pin in &net.pins {
            let entry = parts.entry(pin.part.as_str()).or_default();
            if pin.role == ElectricalType::PowerIn {
                entry.0.push(pin);
            }
            entry.1 |= returns.contains(&i);
        }
    }
    for (part, (powered, reaches)) in parts {
        if !powered.is_empty() && !reaches {
            out.push(finding(
                "missing return path",
                &powered,
                format!("{part} takes power but none of its pins reaches a return"),
            ));
        }
    }
    out
}

/// The nets of `file` with each terminal's role, read from the sheet's own symbols. A dangling
/// terminal is a net of its own; one marked deliberately unconnected is left out.
pub(crate) fn check_sheet(file: &SheetFile) -> Result<Vec<Finding>, String> {
    let graph = file.graph()?;
    let pin = |id: &PinId| -> Option<Pin> {
        let instance = file.symbol_by_uuid(&id.symbol)?;
        let symbol = file.lib_symbols().iter().find(|s| s.name == instance.lib_id)?;
        // A derived symbol takes its pins from the symbol it extends.
        let role = symbol
            .pin(&id.number)
            .or_else(|| {
                let base = symbol.extends.as_deref()?;
                file.lib_symbols()
                    .iter()
                    .find(|s| s.short_name() == base)?
                    .pin(&id.number)
            })
            .map_or(ElectricalType::Unspecified, |p| p.electrical);
        let property = |key: &str| {
            instance
                .properties
                .iter()
                .find(|p| p.key == key)
                .map(|p| p.value.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let source = (property("Sim.Device").as_deref() == Some("V"))
            .then(|| id.number == "1");
        Some(Pin {
            name: file.display(id),
            part: instance.reference.clone(),
            role,
            source,
            max_volts: property("Ailuros Max Volts").and_then(|v| v.parse().ok()),
            exception: property("Ailuros ERC Exception"),
        })
    };
    let mut nets: Vec<Net> = graph
        .groups
        .iter()
        .enumerate()
        .map(|(i, group)| Net {
            names: graph
                .net_names
                .get(&i)
                .cloned()
                .or_else(|| graph.names.get(&i).map(|n| BTreeSet::from([n.clone()])))
                .unwrap_or_default(),
            pins: group.iter().filter_map(&pin).collect(),
        })
        .collect();
    nets.extend(graph.dangling.iter().filter_map(&pin).map(|p| Net {
        names: BTreeSet::new(),
        pins: vec![p],
    }));
    let mut findings = check(&nets);
    for terminal in graph.not_connected().filter_map(pin) {
        findings.push(finding(
            "pin not connected",
            &[&terminal],
            format!("{} has no connection outside its terminal", terminal.name),
        ));
    }
    Ok(findings)
}

/// `Electrical rules`: each finding with its pins, and its basis where excused.
pub(crate) fn text(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "no electrical rule finding on the root sheet".to_owned();
    }
    let open = findings.iter().filter(|f| f.excused.is_none()).count();
    let each: Vec<String> = findings
        .iter()
        .map(|f| {
            let basis = f
                .excused
                .as_ref()
                .map(|b| format!(" · excused: {b}"))
                .unwrap_or_default();
            format!("{} at {}: {}{basis}", f.rule, f.pins.join(", "), f.why)
        })
        .collect();
    format!("{open} open finding(s) · {}", each.join(" | "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ElectricalType as E;

    fn pin(name: &str, role: E) -> Pin {
        Pin {
            name: name.to_owned(),
            part: name.split('.').next().unwrap_or(name).to_owned(),
            role,
            source: None,
            max_volts: None,
            exception: None,
        }
    }

    fn net(names: &[&str], pins: Vec<Pin>) -> Net {
        Net {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            pins,
        }
    }

    #[test]
    fn supply_rules_read_a_scoped_label_without_renaming_its_net() {
        assert!(is_return("/GND"));
        assert_eq!(supply_volts("/+3V3"), Some(3.3));
        assert_eq!(supply_volts("/branch/+5V"), Some(5.));
    }

    /// 10 line 43: each rule finds its case and attaches to its pins; an excused part keeps its
    /// finding with the basis; a substituted part with a lower rating is found on recheck.
    #[test]
    fn each_rule_names_its_pins_and_an_exception_keeps_its_basis() {
        let source = |n: &str, positive: bool| Pin {
            source: Some(positive),
            ..pin(n, E::Passive)
        };
        let healthy = vec![
            net(&["+5V"], vec![source("V1.1", true), pin("U1.8", E::PowerIn)]),
            net(&["GND"], vec![source("V1.2", false), pin("U1.4", E::PowerIn)]),
            net(&[], vec![pin("U1.1", E::Output), pin("R1.1", E::Passive)]),
        ];
        assert!(check(&healthy).is_empty(), "{:?}", check(&healthy));

        let broken = vec![
            net(&["+3V3"], vec![pin("U2.8", E::PowerIn)]),
            net(&["OUT"], vec![pin("U1.1", E::Output), pin("U3.1", E::Output)]),
            net(&["IN"], vec![pin("U4.2", E::Input)]),
            net(&["SDA"], vec![pin("U5.3", E::OpenCollector), pin("U6.3", E::Input)]),
            net(&["+5V", "+3V3"], vec![pin("C1.1", E::Passive)]),
        ];
        let found = check(&broken);
        let rule = |r: &str| found.iter().filter(|f| f.rule == r).collect::<Vec<_>>();
        assert_eq!(rule("missing supply")[0].pins, vec!["U2.8"]);
        assert_eq!(rule("conflicting drivers")[0].pins, vec!["U1.1", "U3.1"]);
        assert!(rule("incompatible pin roles").iter().any(|f| f.pins == vec!["U4.2"]));
        assert_eq!(rule("missing pull-up")[0].pins, vec!["U5.3"]);
        assert!(rule("voltage domains")[0].why.contains("3.3 V and 5 V"));
        assert!(rule("missing return path").iter().any(|f| f.pins == vec!["U2.8"]));

        // An exception keeps the finding, with its basis.
        let excused = vec![net(
            &["IN"],
            vec![Pin {
                exception: Some("driven by the test fixture through J9".into()),
                ..pin("U4.2", E::Input)
            }],
        )];
        let said = text(&check(&excused));
        assert!(said.starts_with("0 open finding(s)"), "{said}");
        assert!(said.contains("excused: driven by the test fixture through J9"), "{said}");

        // A substituted part rated 3.6 V on the 5 V rail is found when it is checked again.
        let mut substituted = healthy.clone();
        substituted[0].pins[1].max_volts = Some(3.6);
        let found = check(&substituted);
        assert!(found.iter().any(|f| f.rule == "voltage domains" && f.pins == vec!["U1.8"]));
        assert_eq!(supply_volts("+3V3"), Some(3.3));
        assert_eq!(supply_volts("12V"), Some(12.0));
        assert_eq!(supply_volts("VCC"), None);
    }
}
