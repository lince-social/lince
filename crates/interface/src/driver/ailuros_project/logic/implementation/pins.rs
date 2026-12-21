use super::*;
use crate::driver::{
    ailuros_project::{circuit, firmware},
    experiment::{checked::Checked, selected::Sheet},
};
use lince_ailuros::{
    firmware::{self as fw, Controllers},
    project::c3::PinRole,
};
use lince_ailuros_project::{
    bindings,
    power::record::{self, PowerRecord},
};

#[derive(Clone, Debug)]
struct Pin {
    pad: String,
    endpoint: String,
    firmware: String,
}
pub(super) struct Constraints {
    pub mhz: u32,
    pins: BTreeMap<String, Pin>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Bridge {
    pub mapping: BTreeMap<String, String>,
    pub gaps: Vec<String>,
}
pub(in crate::driver::ailuros_project::logic) fn template(c: &Spec) -> String {
    let mut s = String::from(
        "# MHz 25\n# set_io wrapper_bit package_pin # module_bit_port controller_folder.signal\n# Replace ? with a CT256 pad and a firmware pin. Add set_io clk for registered IO.\n",
    );
    for (i, bus) in ["pixel", "bias", "result"].iter().enumerate() {
        for bit in 0..8 {
            s.push_str(&format!("set_io {bus}[{bit}] ? # {}_{bit} ?\n", c.pins[i]))
        }
    }
    s
}
impl Constraints {
    pub fn read(s: &str) -> Result<Self, String> {
        if s.len() > 32768 || !s.is_ascii() {
            return Err("Use an ASCII PCF up to 32 KiB.".into());
        }
        let mut expected = (0..8)
            .flat_map(|i| ["pixel", "bias", "result"].map(|b| format!("{b}[{i}]")))
            .collect::<BTreeSet<_>>();
        let mut pins = BTreeMap::new();
        let mut pads = BTreeSet::new();
        let mut mhz = None;
        for (line, row) in s.lines().enumerate() {
            let (cmd, comment) = row.split_once('#').unwrap_or((row, ""));
            let words = comment.split_whitespace().collect::<Vec<_>>();
            if cmd.trim().is_empty() {
                if words.first() == Some(&"MHz") {
                    if words.len() != 2 || !fpga::FREQUENCIES.contains(&words[1]) || mhz.is_some() {
                        return Err(format!(
                            "Declare one # MHz target from {:?}.",
                            fpga::FREQUENCIES
                        ));
                    }
                    mhz = words[1].parse::<u32>().ok()
                }
                continue;
            }
            let fields = cmd.split_whitespace().collect::<Vec<_>>();
            let ["set_io", signal, pad] = fields.as_slice() else {
                return Err(format!(
                    "PCF line {} · use set_io wrapper_bit pad.",
                    line + 1
                ));
            };
            if (*signal != "clk" && !expected.remove(*signal)) || pins.contains_key(*signal) {
                return Err(format!("Duplicate or unknown signal {signal}."));
            }
            if !(2..=3).contains(&pad.len())
                || !b"ABCDEFGHJKLMNPRT".contains(&pad.as_bytes()[0])
                || !pad[1..]
                    .parse::<u8>()
                    .is_ok_and(|n| (1..=16).contains(&n) && n.to_string() == pad[1..])
                || !pads.insert(*pad)
            {
                return Err(format!(
                    "Use one distinct CT256 package pin per signal. Review {signal} at {pad}."
                ));
            }
            let endpoint = words.first().copied().unwrap_or("?").to_string();
            let firmware = words.get(1).copied().unwrap_or("?").to_string();
            pins.insert(
                signal.to_string(),
                Pin {
                    pad: pad.to_string(),
                    endpoint,
                    firmware,
                },
            );
        }
        if let Some(name) = expected.first() {
            return Err(format!("Missing constraint for {name}."));
        }
        Ok(Self {
            mhz: mhz.ok_or("Add # MHz followed by the target frequency.")?,
            pins,
        })
    }
    pub fn registered(&self) -> bool {
        self.pins.contains_key("clk")
    }
    pub fn tool_input(&self) -> Vec<u8> {
        self.pins
            .iter()
            .map(|(bit, p)| format!("set_io {bit} {}\n", p.pad))
            .collect::<String>()
            .into_bytes()
    }
    pub fn bridge(&self, s: &Session, c: &Spec, inputs: &mut Inputs) -> Result<Bridge, String> {
        let mut map = Bridge {
            mapping: BTreeMap::new(),
            gaps: vec![],
        };
        for (path, record) in s.sources() {
            if record.role != lince_ailuros_package::Role::Derived
                && (path.starts_with("electronics/")
                    || path.starts_with(bindings::DIR_PATH)
                    || path == bindings::ONE_PATH
                    || path == fw::PATH
                    || path == record::PATH
                    || path == lince_ailuros_project::bench::CONTACTS_PATH
                    || path.starts_with("firmware/")
                        && (path.ends_with("/pins.json") || path.ends_with("/target.json")))
            {
                inputs.add(s, path)?
            }
        }
        let endpoints = s.endpoints().map_err(|e| e.to_string());
        let parts = circuit::sheet(s);
        let sheet = Sheet::of(s);
        let power = PowerRecord::read(s.bytes_of(record::PATH)).map_err(|e| e.to_string());
        let controllers = Controllers::read(s.bytes_of(fw::PATH));
        let mut occupied = BTreeSet::new();
        let mut joined = BTreeSet::new();
        // Several bus bits can lead to one controller. Resolve its board
        // once for this immutable session, including failed validations.
        let mut verified = BTreeMap::new();
        let mut device = None;
        let mut checked = None;
        for (port, p) in &self.pins {
            let dir = if port.starts_with("result[") {
                Direction::Out
            } else {
                Direction::In
            };
            let source = ["pixel", "bias", "result"]
                .into_iter()
                .enumerate()
                .find_map(|(i, b)| {
                    port.strip_prefix(b).map(|tail| {
                        format!(
                            "{}{} · {}.{}{}",
                            c.ports[i], tail, c.module, c.pins[i], tail
                        )
                    })
                })
                .unwrap_or_else(|| "registered clock".into());
            let mut trail = format!(
                "{source} → {port} → {} → {}.{}",
                p.pad, c.module, p.endpoint
            );
            let mut resolve = || -> Result<(), String> {
                let end = endpoints
                    .as_ref()
                    .map_err(String::clone)?
                    .get(&c.module, &p.endpoint)
                    .ok_or("Bind the named bit to a placement terminal.")?;
                if end.kernel.direction != dir
                    || !matches!(end.kernel.kind, Kind::Signal(Data::Bool))
                    || !occupied.insert(p.endpoint.clone())
                {
                    return Err(format!("Choose a distinct one-bit {dir} terminal."));
                }
                let pin = end
                    .sheet
                    .found()
                    .ok_or_else(|| format!("Resolve the symbol pin · {:?}", end.sheet))?;
                let pads = end
                    .pads
                    .found()
                    .ok_or_else(|| format!("Resolve board pads · {:?}", end.pads))?;
                if pin.pin != p.pad || !pads.pads.contains(&p.pad) {
                    return Err("Package, sheet pin and PCB pad numbers must agree.".into());
                }
                let identity = (
                    pin.reference.clone(),
                    pads.board.clone(),
                    pads.footprint_uuid.clone(),
                );
                if device.get_or_insert_with(|| identity.clone()) != &identity {
                    return Err("Keep the assignments on a single FPGA footprint.".into());
                }
                let project = parts.as_ref().map_err(String::clone)?;
                let pin_id = project.terminal(&format!("{}.{}", pin.reference, pin.pin))?;
                if pin_id.symbol != pin.symbol_uuid || pin_id.path != pin.sheet_path {
                    return Err("Rebind the changed sheet occurrence.".into());
                }
                let graph = project.graph();
                let group = graph.group_of(pin_id).ok_or("The pin is disconnected.")?;
                if !joined.insert(group) {
                    return Err("Two package pins share a net.".into());
                }
                let nets = graph
                    .net_names
                    .get(&group)
                    .ok_or("Name the signal net on the schematic.")?;
                let part = project
                    .parts()?
                    .into_iter()
                    .find(|part| part.pins.get(&pin.pin) == Some(pin_id))
                    .ok_or("Missing symbol definition.")?;
                trail.push_str(&format!(
                    " → {} · {}.{} · {} {} · nets {nets:?}",
                    part.symbol, pin.reference, pin.pin, pads.board, pads.footprint_uuid
                ));
                let load = power
                    .as_ref()
                    .map_err(String::clone)?
                    .load_of(&pin.reference)
                    .ok_or("Declare this component's supply and return under Power.")?;
                let model = sheet.as_ref().map_err(String::clone)?;
                let node = if let Some(current) = &checked {
                    current
                } else {
                    let ret = model.resolve(&load.ret.label())?;
                    checked.insert(Checked::of(model, &ret)?)
                };
                let signal = model.resolve(&format!("{}.{}", pin.reference, pin.pin))?;
                let supply = model.resolve(&load.supply.label())?;
                let signal_node = node.node(&signal).ok_or("Signal has no circuit node.")?;
                let supply_node = node.node(&supply).ok_or("Supply has no circuit node.")?;
                if signal_node == 0 || supply_node == 0 || signal_node == supply_node {
                    return Err("Separate the signal, rail and return.".into());
                }
                trail.push_str(&format!(
                    " · rail {} node {supply_node} · return {} · signal node {signal_node}",
                    load.supply.label(),
                    load.ret.label()
                ));
                let (folder, signal) = p
                    .firmware
                    .split_once('.')
                    .ok_or("Add controller_folder.signal after the endpoint.")?;
                let controller = controllers
                    .as_ref()
                    .map_err(String::clone)?
                    .all()
                    .iter()
                    .find(|ctrl| ctrl.folder == folder)
                    .ok_or("Choose a firmware project.")?;
                let pins = verified
                    .entry(controller.folder.clone())
                    .or_insert_with(|| firmware::wired_signals(s, controller, inputs))
                    .as_ref()
                    .map_err(String::clone)?;
                let gpio = pins
                    .by_signal
                    .get(signal)
                    .ok_or("Map this signal in Rust firmware.")?;
                let driven = matches!(gpio.role, PinRole::Output | PinRole::Clock | PinRole::Reset);
                if !gpio.net.as_ref().is_some_and(|n| nets.contains(n))
                    || if dir == Direction::In {
                        !driven
                    } else {
                        gpio.role != PinRole::Input
                    }
                {
                    return Err("Use a wired GPIO on this net with the opposing direction.".into());
                }
                trail.push_str(&format!(
                    " → {} GPIO{} ({})",
                    controller.placement, gpio.gpio, p.firmware
                ));
                Ok(())
            };
            if let Err(e) = resolve() {
                map.gaps.push(format!("{port} · {e}"))
            }
            map.mapping.insert(port.clone(), trail);
        }
        Ok(map)
    }
}
