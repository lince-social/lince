//! Logical equivalence across routing. New non-inverting buffers may split
//! nets. Every other instance and endpoint must keep its original function,
//! direction and unique driver, including each bit of the register banks.
use super::*;
use crate::silicon::{layout::End, models::Behavior};

/// Routed net -> logical signal, after contraction of buffer connections.
pub fn correspondence(
    l: &Layout,
    p: &Plan,
    t: &Technology,
) -> Result<BTreeMap<String, String>, String> {
    p.library.check()?;
    let mut names = BTreeMap::new();
    let mut loads = vec![];
    let mut ends = BTreeSet::new();
    let k = &t.kit.routing;
    let pins = ["clk".to_owned(), k.power.clone(), k.ground.clone()]
        .into_iter()
        .chain((0..8).flat_map(|i| {
            [
                format!("pixel[{i}]"),
                format!("bias[{i}]"),
                format!("result[{i}]"),
            ]
        }))
        .collect::<BTreeSet<_>>();
    if l.pins.keys().ne(pins.iter()) {
        return Err("Match all data and clock ports and both power terminals in DEF.".into());
    }
    let mut driver = |net: &str, root: String| -> Result<(), String> {
        if names.insert(net.to_owned(), root).is_some() {
            return Err(format!("Multiple drivers on {net}."));
        }
        Ok(())
    };
    let mut wire = |id: &str, pin: &str| -> Result<String, String> {
        let end = End::new(id, pin);
        if !ends.insert(end.clone()) {
            return Err(format!("Duplicate endpoint {}.", end.key()));
        }
        let name = l
            .connected
            .get(&end)
            .ok_or_else(|| format!("Missing signal {}.", end.key()))?;
        if l.nets[name].supply {
            return Err(format!("Signal {} tied to a supply.", end.key()));
        }
        Ok(name.clone())
    };
    for name in ["clk".to_owned()]
        .into_iter()
        .chain((0..8).flat_map(|i| [format!("pixel[{i}]"), format!("bias[{i}]")]))
    {
        driver(&wire("PIN", &name)?, name)?;
    }
    for i in 0..8 {
        let name = format!("result[{i}]");
        loads.push((wire("PIN", &name)?, name));
    }
    let gates = p
        .gates
        .iter()
        .map(|g| (g.name.as_str(), g))
        .collect::<BTreeMap<_, _>>();
    let mut buffers = BTreeMap::new();
    for (id, part) in &l.components {
        let cell = &t.models.circuits[&part.cell];
        let output = wire(id, &cell.output)?;
        if let Some(g) = gates.get(id.as_str()) {
            if p.library.cells[&g.function].name != part.cell {
                return Err(format!("Cell at {id} changed."));
            }
            driver(&output, g.to.clone())?;
            for (pin, logical) in cell.inputs.iter().zip(&g.from) {
                loads.push((wire(id, pin)?, logical.clone()))
            }
        } else if cell.behavior == Behavior::Buffer && cell.inputs.len() == 1 {
            let input = wire(id, &cell.inputs[0])?;
            if buffers.insert(output.clone(), input).is_some() {
                return Err(format!("Conflicting buffers on {output}."));
            }
        } else {
            return Err(format!("Review unexpected physical cell {id}."));
        }
    }
    if gates.keys().any(|id| !l.components.contains_key(*id)) {
        return Err("A mapped instance disappeared.".into());
    }
    for (end, net) in &l.connected {
        if l.nets[net].supply {
            if ![&k.power, &k.ground].contains(&net) || &end.pin != net {
                return Err(format!("Power pin {} on unexpected net {net}.", end.key()));
            }
        } else if !ends.contains(end) {
            return Err(format!("Unmapped terminal {}.", end.key()));
        }
    }
    if buffers.keys().any(|output| names.contains_key(output)) {
        return Err("Buffer and logic drivers conflict.".into());
    }
    for (net, row) in &l.nets {
        if row.supply {
            continue;
        }
        let mut stack = vec![];
        let mut here = net;
        let mut seen = BTreeSet::new();
        while !names.contains_key(here) {
            if !seen.insert(here) {
                return Err(format!("Buffer cycle on {net}."));
            }
            stack.push(here);
            here = buffers
                .get(here)
                .ok_or_else(|| format!("Missing driver on {here}."))?;
        }
        let root = names[here].clone();
        for name in stack {
            names.insert(name.clone(), root.clone());
        }
    }
    for (physical, logical) in loads {
        if names.get(&physical) != Some(&logical) {
            return Err(format!(
                "Connection error · {physical} carries {:?}, expected {logical}.",
                names.get(&physical)
            ));
        }
    }
    Ok(names)
}

/// Validate the public pin names, directions and bit order in either an
/// ANSI header or a bare port list followed by separate declarations.
fn interface(header: &str, declarations: &[&str]) -> Result<(), String> {
    let invalid =
        "Use lince_top with clk, two 8-bit inputs pixel and bias and an 8-bit result, all [7:0].";
    let (module, ports) = header.split_once('(').ok_or(invalid)?;
    if module.split_whitespace().ne(["module", TOP]) {
        return Err(invalid.into());
    }
    let ports = ports.trim_end().strip_suffix(')').ok_or(invalid)?;
    let expected = BTreeMap::from([
        ("clk", "input"),
        ("pixel", "input[7:0]"),
        ("bias", "input[7:0]"),
        ("result", "output[7:0]"),
    ]);
    let mut seen = BTreeSet::new();
    let mut declare = |row: &str| -> Result<(), String> {
        let mut direction = String::new();
        for entry in row.split(',') {
            let word = entry.trim();
            let name = if let Some(kind) = ["input", "output"]
                .into_iter()
                .find(|key| word.starts_with(*key))
            {
                let after_keyword =
                    |value: &str| value.starts_with(char::is_whitespace) || value.starts_with('[');
                let rest = &word[kind.len()..];
                if !after_keyword(rest) {
                    return Err(invalid.into());
                }
                let rest = rest.trim_start();
                let rest = rest
                    .strip_prefix("wire")
                    .filter(|s| after_keyword(s))
                    .unwrap_or(rest)
                    .trim_start();
                direction = kind.to_owned();
                if let Some((range, name)) = rest.split_once(']') {
                    direction.extend(range.chars().filter(|c| !c.is_whitespace()));
                    direction.push(']');
                    name.trim()
                } else {
                    rest
                }
            } else {
                word
            };
            if expected.get(name).copied() != Some(direction.as_str())
                || !seen.insert(name.to_owned())
            {
                return Err(invalid.into());
            }
        }
        Ok(())
    };
    if declarations.is_empty() {
        declare(ports)?;
    } else {
        let names = ports.split(',').map(str::trim).collect::<Vec<_>>();
        if names.len() != expected.len()
            || names
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .ne(expected.keys().copied())
        {
            return Err(invalid.into());
        }
        for line in declarations {
            declare(line)?;
        }
    }
    if seen.len() != expected.len() {
        return Err(invalid.into());
    }
    Ok(())
}

/// A routed block can expose the two PDN terminals as top-level inouts
/// even in a signal-only export. Preserve the raw output and the complete
/// DEF. Exclude only the kit's declared pair from the timing interface,
/// only if neither occurs anywhere in the logic. Register all other ports
/// and connections exactly as written by the router.
pub(crate) fn timing_netlist<'a>(
    src: &'a str,
    kit: &crate::silicon::technology::Kit,
) -> Result<std::borrow::Cow<'a, str>, String> {
    use std::borrow::Cow;

    if src.len() > 16 * 1024 * 1024 {
        return Err("Use a small structural netlist.".into());
    }
    if !src.split_whitespace().any(|word| word == "inout") {
        return Ok(Cow::Borrowed(src));
    }
    kit.check()?;
    let supplies = [kit.routing.power.as_str(), kit.routing.ground.as_str()];
    let bad = "Only the two unused scalar power and ground terminals may be inouts.";
    let (header, body) = src.split_once(';').ok_or(bad)?;
    let (top, ports) = header.split_once('(').ok_or(bad)?;
    let ports = ports.trim_end().strip_suffix(')').ok_or(bad)?;
    let mut seen = BTreeSet::new();
    let mut signals = Vec::new();
    for name in ports.split(',').map(str::trim) {
        if supplies.contains(&name) {
            if !seen.insert(name) {
                return Err(bad.into());
            }
        } else {
            signals.push(name);
        }
    }
    if seen.len() != 2 {
        return Err(bad.into());
    }
    let header = format!("{top}({})", signals.join(", "));
    let mut view = format!("{header};");
    let mut declarations = Vec::new();
    for part in body.split_inclusive(';') {
        let line = part.trim().trim_end_matches(';');
        let mut words = line.split_whitespace();
        match words.next() {
            Some("inout") => {
                let name = words.next().ok_or(bad)?;
                if words.next().is_some() || !seen.remove(name) {
                    return Err(bad.into());
                }
                continue;
            }
            Some("input" | "output") => declarations.push(line),
            _ => {}
        }
        if part.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
            .any(|word| supplies.contains(&word))
        {
            return Err(bad.into());
        }
        view.push_str(part);
    }
    if !seen.is_empty() {
        return Err(bad.into());
    }
    interface(&header, &declarations)?;
    Ok(Cow::Owned(view))
}

/// Check that the routed structural Verilog submitted to STA names the
/// very same physical instances and pins. No behavioral replacements,
/// assignments, parameters or HDL commands are interpreted here.
pub fn netlist(src: &str, l: &Layout, t: &Technology) -> Result<(), String> {
    let signal = timing_netlist(src, &t.kit)?;
    let src = signal
        .lines()
        .map(|v| v.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ");
    let mut parts = src.split(';');
    let header = parts.next().unwrap_or_default().trim();
    let mut declarations = vec![];
    let mut done = false;
    let mut seen = BTreeSet::new();
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if done {
            return Err("Unexpected statements after lince_top.".into());
        }
        if part == "endmodule" {
            done = true;
            continue;
        }
        let keyword = part.split_whitespace().next().ok_or("Missing cell type.")?;
        if matches!(keyword, "wire" | "input" | "output")
            || keyword.starts_with("input[")
            || keyword.starts_with("output[")
        {
            if keyword != "wire" {
                declarations.push(part);
            }
            if part.contains('=') || part.contains('(') {
                return Err("Use simple declarations.".into());
            }
            continue;
        }
        let (prefix, pins) = part
            .split_once('(')
            .ok_or_else(|| format!("Unsupported statement {keyword}."))?;
        let mut words = prefix.split_whitespace();
        let cell = words.next().ok_or("Missing master.")?;
        let inst = words
            .next()
            .ok_or("Missing instance.")?
            .trim_start_matches('\\');
        let physical = l
            .components
            .get(inst)
            .ok_or_else(|| format!("STA instance {inst} absent in DEF."))?;
        if physical.cell != cell || words.next().is_some() || !seen.insert(inst) {
            return Err(format!("Repeated or mismatched {inst} in routed Verilog."));
        }
        let spec = &t.models.circuits[cell];
        let mut need = spec
            .inputs
            .iter()
            .chain([&spec.output])
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let pins = pins
            .trim()
            .strip_suffix(')')
            .ok_or("Missing connection list.")?;
        for entry in pins.split(',') {
            let (pin, value) = entry
                .trim()
                .strip_prefix('.')
                .and_then(|v| v.split_once('('))
                .ok_or("Use named scalar ports.")?;
            let pin = pin.trim();
            let net = value
                .trim()
                .strip_suffix(')')
                .ok_or("Incomplete scalar port.")?
                .trim()
                .trim_start_matches('\\')
                .replace(' ', "");
            if !need.remove(pin) || l.connected.get(&End::new(inst, pin)) != Some(&net) {
                return Err(format!(
                    "DEF and timing netlist disagree at {inst}.{pin} · {net}."
                ));
            }
        }
        if !need.is_empty() {
            return Err(format!("Incomplete ports on {inst}."));
        }
    }
    interface(header, &declarations)?;
    if !done || seen.len() != l.components.len() {
        return Err("Incomplete routed netlist.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::interface;

    #[test]
    fn the_timing_view_separates_only_the_two_unused_process_supplies() {
        use super::timing_netlist;
        let kit = crate::silicon::library::template::kit();
        let raw = "module lince_top (VSS, bias, clk, pixel, VDD, result);
 inout VDD;
 input [7:0] bias;
 input clk;
 inout VSS;
 input [7:0] pixel;
 output [7:0] result;
 DFF_X1 g0 (.D(pixel[0]), .CK(clk), .Q(p0));
endmodule";
        let expected = "module lince_top (bias, clk, pixel, result);
 input [7:0] bias;
 input clk;
 input [7:0] pixel;
 output [7:0] result;
 DFF_X1 g0 (.D(pixel[0]), .CK(clk), .Q(p0));
endmodule";
        assert_eq!(timing_netlist(raw, &kit).unwrap(), expected);
        assert_eq!(timing_netlist(expected, &kit).unwrap(), expected);
        for bad in [
            raw.replace("VSS", "stray"),
            raw.replace("VDD,", "VSS,"),
            raw.replace("inout VDD;", ""),
            raw.replace("inout VSS", "input VSS"),
            raw.replace("pixel[0]", "VDD"),
            raw.replace("7:0", "0:7"),
            raw.replace("output", "input"),
            raw.replace("input clk;", "input clk; inout extra;"),
        ] {
            assert!(timing_netlist(&bad, &kit).is_err(), "{bad}");
        }
    }

    #[test]
    fn routed_ports_preserve_bit_order_direction_and_identity() {
        let header =
            "module lince_top(input clk, input wire [7:0] pixel, bias, output [7:0] result)";
        interface(header, &[]).unwrap();
        interface(
            "module lince_top(result,pixel,bias,clk)",
            &[
                "input clk",
                "input [7:0] pixel, bias",
                "output [7:0] result",
            ],
        )
        .unwrap();
        for change in [
            header.replace("7:0", "0:7"),
            header.replace("output", "input"),
            header.replace("bias", "pixel"),
            header.replace("clk", "wireclk"),
        ] {
            assert!(interface(&change, &[]).is_err());
        }
    }
}
