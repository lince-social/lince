//! Named transistor models and intended connectivity for one power
//! domain. These compact models bound a study. Each still needs measured
//! calibration and independent process checks before a manufacturing claim.
use super::{
    gates::{Function, Library},
    technology::{Kit, token},
    *,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    N,
    P,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub channel: Channel,
    /// Magnitude, positive for either channel.
    pub threshold_v: f64,
    pub on_ohm_um: f64,
    pub gate_ff_um: f64,
    pub leakage_nw_um: f64,
    pub min_length_nm: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transistor {
    pub model: String,
    pub gate: String,
    pub source: String,
    pub drain: String,
    pub body: String,
    pub width_nm: u32,
    pub length_nm: u32,
}
impl Transistor {
    pub fn pins(&self) -> [(&'static str, &str); 4] {
        [
            ("G", &self.gate),
            ("S", &self.source),
            ("D", &self.drain),
            ("B", &self.body),
        ]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Behavior {
    Inverter,
    Buffer,
    And,
    Or,
    Xor,
    Dff,
}
impl From<Function> for Behavior {
    fn from(f: Function) -> Self {
        match f {
            Function::And => Self::And,
            Function::Or => Self::Or,
            Function::Xor => Self::Xor,
            Function::Dff => Self::Dff,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Circuit {
    pub behavior: Behavior,
    pub inputs: Vec<String>,
    pub output: String,
    pub width_nm: u32,
    pub height_nm: u32,
    pub transistors: BTreeMap<String, Transistor>,
}
impl Circuit {
    pub fn terminals(&self, k: &Kit) -> BTreeMap<String, String> {
        let mut nodes = BTreeMap::new();
        for net in self
            .inputs
            .iter()
            .chain([&self.output, &k.routing.power, &k.routing.ground])
        {
            nodes.insert(net.clone(), net.clone());
        }
        for (id, t) in &self.transistors {
            for (pin, net) in t.pins() {
                nodes.insert(format!("{id}.{pin}"), net.into());
            }
        }
        nodes
    }
    pub fn describe(&self, k: &Kit, filter: &str) -> Result<String, String> {
        let nodes = self.terminals(k);
        let signal = nodes.get(filter).map(String::as_str).unwrap_or(filter);
        let mut rows = vec![];
        for (id, t) in &self.transistors {
            if !filter.is_empty()
                && filter != "all"
                && filter != id
                && !t.pins().iter().any(|(_, n)| *n == signal)
            {
                continue;
            }
            rows.push(format!(
                "{id} · {} · W {} nm · L {} nm · G {} · S {} · D {} · B {}",
                t.model, t.width_nm, t.length_nm, t.gate, t.source, t.drain, t.body
            ));
        }
        if rows.is_empty() {
            return Err(format!("No transistor or local node {filter}."));
        }
        Ok(rows.join("\n"))
    }
    fn validate(&self, k: &Kit, models: &BTreeMap<String, Model>) -> Result<(), String> {
        let pins = self
            .inputs
            .iter()
            .chain([&self.output, &k.routing.power, &k.routing.ground])
            .collect::<BTreeSet<_>>();
        let count = match self.behavior {
            Behavior::Inverter | Behavior::Buffer => 1,
            _ => 2,
        };
        if self.inputs.len() != count
            || pins.len() != count + 3
            || pins.iter().any(|n| !token(n))
            || !(1..=1_000_000).contains(&self.width_nm)
            || !(1..=1_000_000).contains(&self.height_nm)
            || !(2..=256).contains(&self.transistors.len())
        {
            return Err("Review the cell bounds, pins, polarity and device count.".into());
        }
        let mut used = BTreeMap::<&str, usize>::new();
        for (id, t) in &self.transistors {
            let m = models
                .get(&t.model)
                .ok_or_else(|| format!("{id} needs model {}.", t.model))?;
            let rail = match m.channel {
                Channel::N => &k.routing.ground,
                Channel::P => &k.routing.power,
            };
            if !token(id)
                || pins.contains(id)
                || t.source == t.drain
                || &t.body != rail
                || !(m.min_length_nm..=self.width_nm).contains(&t.length_nm)
                || !(1..=self.height_nm).contains(&t.width_nm)
            {
                return Err(format!(
                    "{id} · check dimensions, body tie and terminal identities."
                ));
            }
            for (_, net) in t.pins() {
                if !token(net) {
                    return Err(format!("{id} · name the local node {net}."));
                }
                *used.entry(net).or_default() += 1;
            }
        }
        for pin in &pins {
            if !used.contains_key(pin.as_str()) {
                return Err(format!("Unconnected cell pin {pin}."));
            }
        }
        for (net, count) in used {
            if count < 2 && !pins.iter().any(|p| p.as_str() == net) {
                return Err(format!("Floating internal node {net}."));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Models {
    pub reference_voltage: f64,
    pub reference_c: f64,
    /// Local slopes of the study's calibrated delay and leakage laws.
    pub delay_per_k: f64,
    pub leakage_per_k: f64,
    pub devices: BTreeMap<String, Model>,
    pub circuits: BTreeMap<String, Circuit>,
}
impl Models {
    pub fn validate(&self, k: &Kit, lib: &Library) -> Result<(), String> {
        k.check()?;
        lib.check()?;
        if !(k.voltage[0]..=k.voltage[1]).contains(&self.reference_voltage)
            || !(k.temperature_c[0]..=k.temperature_c[1]).contains(&self.reference_c)
            || !(-0.05..=0.05).contains(&self.delay_per_k)
            || !(0.0..=0.2).contains(&self.leakage_per_k)
            || !(2..=128).contains(&self.devices.len())
            || !(5..=128).contains(&self.circuits.len())
        {
            return Err("Review device operating limits, model slopes and cell count.".into());
        }
        for (id, m) in &self.devices {
            if !token(id)
                || !(0.0..k.voltage[0]).contains(&m.threshold_v)
                || !(1..=1_000_000).contains(&m.min_length_nm)
                || ![m.on_ohm_um, m.gate_ff_um, m.leakage_nw_um]
                    .iter()
                    .all(|x| (1e-12..=1e12).contains(x))
            {
                return Err(format!(
                    "Review model {id}, its units and threshold against minimum voltage."
                ));
            }
        }
        for (id, cell) in &self.circuits {
            if !token(id) {
                return Err(format!("Use a plain cell identifier for {id}."));
            }
            cell.validate(k, &self.devices)
                .map_err(|e| format!("{id} · {e}"))?
        }
        for (f, spec) in &lib.cells {
            let name = &spec.name;
            let cell = self
                .circuits
                .get(name)
                .ok_or_else(|| format!("Add the circuit view of {name}."))?;
            if cell.behavior != Behavior::from(*f)
                || cell.inputs != spec.inputs
                || cell.output != spec.output
                || cell.width_nm != spec.width_nm
                || cell.height_nm != spec.height_nm
            {
                return Err(format!("Cell {name} does not match the selected map."));
            }
        }
        if self
            .circuits
            .get(&k.routing.clock_buffer)
            .is_none_or(|c| c.behavior != Behavior::Buffer)
        {
            return Err("Supply a circuit model for the selected clock buffer.".into());
        }
        Ok(())
    }
}
