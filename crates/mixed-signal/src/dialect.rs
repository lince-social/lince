//! Version admission and the explicit passive SPICE exchange subset.
//! Imported definitions contain a single .SUBCKT. R, C and L take SI values
//! (optionally a SPICE scale suffix), with zero initial storage. Includes,
//! expressions, nested definitions, global nodes and control cards are outside
//! this dialect. The original text is retained for a separately run reference.
use lince_network_solver::{Element, ElementId, Model, Node};
use std::collections::{BTreeMap, BTreeSet};

pub const EVALUATOR: &str = "lince-network-solver/0.1.0";
pub const NATIVE_DIALECT: &str = "lince-mixed-signal/1";
pub const SPICE_DIALECT: &str = "spice-passive/1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    NativeV1,
    PassiveSpiceV1,
}

impl Profile {
    pub fn admit(evaluator: &str, dialect: &str) -> Result<Self, String> {
        match (evaluator, dialect) {
            (EVALUATOR, NATIVE_DIALECT) => Ok(Self::NativeV1),
            (EVALUATOR, SPICE_DIALECT) => Ok(Self::PassiveSpiceV1),
            _ => Err(format!(
                "unsupported evaluator {evaluator:?} or dialect {dialect:?}"
            )),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Provenance {
    pub revision: String,
    pub origin: String,
    pub reuse_terms: String,
}

#[derive(Debug)]
struct Device {
    name: String,
    pins: [usize; 2],
    model: Model,
}

#[derive(Debug)]
pub struct PassiveModel<'a> {
    name: String,
    ports: Vec<String>,
    /// Every node by its index as first written: the ports in header order, then each internal
    /// node in the order an element first names it.
    node_names: Vec<String>,
    node_count: usize,
    devices: Vec<Device>,
    source: &'a str,
    provenance: Provenance,
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn scaled_value(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    let scales = [
        ("meg", 1e6),
        ("t", 1e12),
        ("g", 1e9),
        ("k", 1e3),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
    ];
    let (number, scale) = scales
        .iter()
        .find_map(|(suffix, scale)| lower.strip_suffix(*suffix).map(|v| (v, *scale)))
        .unwrap_or((&lower, 1.));
    let value = number.parse::<f64>().ok()? * scale;
    (value.is_finite() && value > 0. && (1. / value).is_finite()).then_some(value)
}

impl<'a> PassiveModel<'a> {
    /// The terminal order comes independently from the schematic-to-model map.
    /// Port matching is case-insensitive as in SPICE. All nodes of an instance,
    /// including its return, must be connected explicitly by the host.
    pub fn parse(
        profile: Profile,
        source: &'a str,
        ordered_ports: &[&str],
        provenance: Provenance,
    ) -> Result<Self, String> {
        if profile != Profile::PassiveSpiceV1 || source.len() > 128 * 1024 || !source.is_ascii() {
            return Err("expected an ASCII passive SPICE subcircuit within 128 KiB".into());
        }
        if [
            &provenance.origin,
            &provenance.revision,
            &provenance.reuse_terms,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            return Err("missing model provenance, revision or reuse terms".into());
        }
        let mut lines = source
            .lines()
            .enumerate()
            .map(|(n, line)| (n + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty() && !line.starts_with('*'));
        let (line, header) = lines.next().ok_or("empty SPICE definition")?;
        let words: Vec<_> = header.split_ascii_whitespace().collect();
        let [subckt, name, terminals @ ..] = words.as_slice() else {
            return Err(format!("line {line}: incomplete subcircuit header"));
        };
        if !subckt.eq_ignore_ascii_case(".subckt")
            || !identifier(name)
            || !(1..=64).contains(&terminals.len())
            || terminals.len() != ordered_ports.len()
        {
            return Err(format!(
                "line {line}: invalid subcircuit header or terminal count"
            ));
        }
        let mut nodes = BTreeMap::new();
        let mut ports = Vec::new();
        for (i, (pin, expected)) in terminals.iter().zip(ordered_ports).enumerate() {
            if !identifier(pin)
                || *pin == "0"
                || !pin.eq_ignore_ascii_case(expected)
                || nodes.insert(pin.to_ascii_lowercase(), i).is_some()
            {
                return Err(format!(
                    "line {line}: invalid, duplicate or permuted terminal {pin:?} at {i}"
                ));
            }
            ports.push((*pin).to_string());
        }
        let mut node_names = ports.clone();
        let mut devices = Vec::new();
        let mut seen = BTreeSet::new();
        let mut end = false;
        for (line, text) in lines {
            let words: Vec<_> = text.split_ascii_whitespace().collect();
            if end || words.len() > 4 {
                return Err(format!(
                    "line {line}: extra content or unsupported device syntax"
                ));
            }
            if words[0].eq_ignore_ascii_case(".ends") {
                if words.len() > 2 || words.get(1).is_some_and(|v| !v.eq_ignore_ascii_case(name)) {
                    return Err(format!("line {line}: .ends name mismatch"));
                }
                end = true;
                continue;
            }
            let [label, a, b, value] = words.as_slice() else {
                return Err(format!(
                    "line {line}: expected a two-terminal passive element"
                ));
            };
            if !identifier(label)
                || !seen.insert(label.to_ascii_lowercase())
                || devices.len() >= 256
            {
                return Err(format!(
                    "line {line}: invalid, duplicate or excessive device {label}"
                ));
            }
            let value =
                scaled_value(value).ok_or_else(|| format!("line {line}: invalid SI value"))?;
            let model = match label.as_bytes()[0].to_ascii_uppercase() {
                b'R' => Model::Resistor { ohms: value },
                b'C' => Model::Capacitor {
                    farads: value,
                    initial_volts: 0.,
                },
                b'L' => Model::Inductor {
                    henries: value,
                    initial_amps: 0.,
                },
                _ => return Err(format!("line {line}: unsupported device {label}")),
            };
            let mut pins = [0; 2];
            for (slot, terminal) in pins.iter_mut().zip([a, b]) {
                if !identifier(terminal) || *terminal == "0" {
                    return Err(format!("line {line}: invalid or global node {terminal}"));
                }
                let key = terminal.to_ascii_lowercase();
                *slot = match nodes.get(&key) {
                    Some(&index) => index,
                    None => {
                        let index = nodes.len();
                        nodes.insert(key, index);
                        node_names.push((*terminal).to_string());
                        index
                    }
                };
            }
            devices.push(Device {
                name: label.to_string(),
                pins,
                model,
            });
        }
        if !end || devices.is_empty() {
            return Err("incomplete or empty subcircuit".into());
        }
        Ok(Self {
            name: name.to_string(),
            ports,
            node_names,
            node_count: nodes.len(),
            devices,
            source,
            provenance,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn ports(&self) -> &[String] {
        &self.ports
    }
    pub fn reference_source(&self) -> &str {
        self.source
    }
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }
    pub fn device_names(&self) -> impl Iterator<Item = &str> {
        self.devices.iter().map(|device| device.name.as_str())
    }
    pub fn internal_nodes(&self) -> usize {
        self.node_count - self.ports.len()
    }
    /// The internal nodes by name, as first written, in index order.
    pub fn internal_node_names(&self) -> &[String] {
        &self.node_names[self.ports.len()..]
    }
    /// Every element as read: its label, its two nodes by name (a port or an internal node, as
    /// first written) and the model the reader took, in [`PassiveModel::device_names`] order.
    pub fn elements(&self) -> impl Iterator<Item = (&str, [&str; 2], Model)> {
        self.devices.iter().map(|device| {
            (
                device.name.as_str(),
                device.pins.map(|pin| self.node_names[pin].as_str()),
                device.model,
            )
        })
    }

    /// Lower one occurrence into solver elements. The caller allocates disjoint
    /// internal-node and device ID ranges across occurrences. Shorted external
    /// pins are allowed. Names from device_names() follow the same element order.
    pub fn instantiate(
        &self,
        external_nodes: &[Node],
        first_internal_node: Node,
        first_element: ElementId,
    ) -> Result<Vec<Element>, String> {
        if external_nodes.len() != self.ports.len() {
            return Err("wrong external terminal count".into());
        }
        let mut nodes = external_nodes.to_vec();
        for i in 0..self.internal_nodes() {
            let node = first_internal_node
                .checked_add(i as u64)
                .ok_or("internal node ID overflow")?;
            if external_nodes.contains(&node) {
                return Err("internal node aliases an external terminal".into());
            }
            nodes.push(node);
        }
        self.devices
            .iter()
            .enumerate()
            .map(|(i, device)| {
                Ok(Element {
                    id: first_element
                        .checked_add(i as u64)
                        .ok_or("element ID overflow")?,
                    a: nodes[device.pins[0]],
                    b: nodes[device.pins[1]],
                    model: device.model,
                })
            })
            .collect()
    }
}
