use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::session::Session;
use lince_ecad::catalogue::component::{self, Bound, Record};
use lince_ecad::kicad::sheet::PinId;
use lince_ecad::kicad::symbol::ElectricalType;

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub name: String,
    pub part: String,
    pub role: ElectricalType,
    pub source: Option<bool>,
    pub resistor: bool,
    pub max_volts: Option<f64>,
    pub limit_source: Option<String>,
    pub exception: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub names: BTreeSet<String>,
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: &'static str,
    pub pins: Vec<String>,
    pub why: String,
    pub excused: Option<String>,
}

pub fn supply_volts(name: &str) -> Option<f64> {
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

pub fn is_return(name: &str) -> bool {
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

pub fn check(nets: &[Net]) -> Vec<Finding> {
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
    let mut high = BTreeMap::<&str, BTreeSet<usize>>::new();
    for (i, net) in nets.iter().enumerate() {
        if returns.contains(&i) {
            continue;
        }
        let supply = net.pins.iter().any(|p| p.source == Some(true) || p.role == E::PowerOut)
            || net.names.iter().any(|name| supply_volts(name).is_some_and(|v| v > 0.)
                || matches!(name.rsplit('/').next(), Some("VDD" | "VCC")));
        if supply {
            for p in net.pins.iter().filter(|p| p.resistor) {
                high.entry(&p.part).or_default().insert(i);
            }
        }
    }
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
        if !open.is_empty() && !net.pins.iter().any(|p| {
            p.resistor && high.get(p.part.as_str())
                .is_some_and(|rails| rails.iter().any(|i| *i != index))
        }) {
            out.push(finding(
                "missing pull-up",
                &open,
                format!("{label} has open-collector pins and no pull-up resistor to a supply"),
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
                        "{} is rated {} V and sits on {label} at {rail} V{}",
                        pin.part,
                        pin.max_volts.unwrap_or_default(),
                        pin.limit_source.as_ref().map(|v| format!(" · {v}")).unwrap_or_default()
                    ),
                ));
            }
        }
    }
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

fn order_limit(s: &Session, id: &str, code: &str, symbol: &str) -> Result<Option<(f64, String)>, String> {
    let path = component::path(id)?;
    let record = Record::read(&path, s.bytes_of(&path)
        .ok_or_else(|| format!("Missing component record {id}"))?)?;
    if record.symbol != symbol {
        return Err(format!("{id} names {}, not {symbol}", record.symbol));
    }
    record.order(code)?;
    let mut limit: Option<(f64, String)> = None;
    for rating in record.ratings.iter().filter(|r| r.applies(code) && r.bound == Bound::Maximum) {
        if !matches!(rating.quantity.trim().to_ascii_lowercase().as_str(),
            "supply voltage" | "voltage" | "vcc" | "vdd")
        {
            continue;
        }
        let (unit, [minimum, _]) = rating.interval()?;
        if unit != "V" || minimum < 0. {
            return Err(format!("Check the voltage limit for {id} {code} at {}", rating.conditions));
        }
        if limit.as_ref().is_none_or(|(v, _)| minimum < *v) {
            limit = Some((minimum, format!(
                "{id} {code} · {} · {}", rating.conditions, rating.source
            )));
        }
    }
    Ok(limit)
}

pub fn check_sheet(session: &Session) -> Result<Vec<Finding>, String> {
    let sheet = session.project_sheet()?;
    let graph = sheet.graph();
    let mut limits = BTreeMap::new();
    let mut orders = BTreeMap::new();
    for id in graph.groups.iter().flatten().chain(&graph.dangling) {
        let key = (&id.path, &id.symbol);
        if limits.contains_key(&key) { continue; }
        let Some(instance) = sheet.at(&id.path).and_then(|f| f.symbol_by_uuid(&id.symbol)) else {
            continue;
        };
        let mut maximum = None;
        for p in instance.properties.iter().filter(|p| p.key == "Ailuros Max Volts") {
            let value = p.value.trim().parse::<f64>().ok()
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or_else(|| format!("{} has an invalid Ailuros Max Volts", instance.reference))?;
            if maximum.replace((value, p.key.clone())).is_some() {
                return Err(format!("{} has repeated Ailuros Max Volts", instance.reference));
            }
        }
        if let Some((record, code)) = instance.component_order()? {
            let order = (record, code, instance.lib_id.as_str());
            if let std::collections::btree_map::Entry::Vacant(entry) = orders.entry(order) {
                entry.insert(order_limit(session, record, code, &instance.lib_id)?);
            }
            if let Some((v, source)) = &orders[&order]
                && maximum.as_ref().is_none_or(|(prior, _)| v < prior)
            {
                maximum = Some((*v, source.clone()));
            }
        }
        limits.insert(key, maximum);
    }
    let pin = |id: &PinId| -> Option<Pin> {
        let file = sheet.at(&id.path)?;
        let instance = file.symbol_by_uuid(&id.symbol)?;
        let symbol = file.lib_symbols().iter().find(|s| s.name == instance.lib_id)?;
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
        let device = property("Sim.Device").or_else(|| {
            symbol.property("Sim.Device").map(|p| p.value.trim().to_owned())
        });
        let source = (device.as_deref() == Some("V")).then(|| id.number == "1");
        let mut part = sheet.reference(id)?;
        if id.path != "/" {
            part = format!("{}/{part}", id.path.trim_end_matches('/'));
        }
        let limit = limits.get(&(&id.path, &id.symbol))?.as_ref();
        Some(Pin {
            name: format!("{part}.{}", id.number),
            part,
            role,
            source,
            resistor: device.as_deref() == Some("R"),
            max_volts: limit.map(|(v, _)| *v),
            limit_source: limit.map(|(_, source)| source.clone()),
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

pub fn text(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "no electrical rule finding on the connected sheets".to_owned();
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
