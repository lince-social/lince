//! One scalar extraction at a time. Keep the actual SPEF node pairs,
//! separate ground and coupling capacitances, and preserve source lines.
//! Endpoint locations are taken from DEF when SPEF has no coordinates.
use super::{
    geometry::check::Islands,
    layout::{End, Layout},
    *,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub line: usize,
    pub from: String,
    pub to: Option<String>,
    pub value: f64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Network {
    pub capacitance_ff: f64,
    pub pins: BTreeMap<End, String>,
    pub resistors_ohm: Vec<Segment>,
    pub capacitors_ff: Vec<Segment>,
}
impl Network {
    pub fn series_sum(&self) -> f64 {
        self.resistors_ohm.iter().map(|r| r.value).sum()
    }
    pub fn connected(&self) -> Result<(), String> {
        if self.pins.len() < 2 || self.resistors_ohm.is_empty() || self.capacitors_ff.is_empty() {
            return Err("Missing pin connections or extracted RC sections.".into());
        }
        let mut nodes = BTreeMap::new();
        for r in &self.resistors_ohm {
            for p in [&r.from, r.to.as_ref().ok_or("Resistance needs two nodes.")?] {
                let n = nodes.len();
                nodes.entry(p).or_insert(n);
            }
        }
        let mut links = Islands::new(nodes.len());
        for r in &self.resistors_ohm {
            links.join(nodes[&r.from], nodes[r.to.as_ref().ok_or("Missing end.")?])
        }
        for (pin, id) in &self.pins {
            if nodes
                .get(id)
                .is_none_or(|i| links.root(*i) != links.root(0))
            {
                return Err(format!("No resistance path to {}.", pin.key()));
            }
        }
        if (0..nodes.len()).any(|i| links.root(i) != links.root(0))
            || self.capacitors_ff.iter().any(|c| {
                !nodes.contains_key(&c.from) && c.to.as_ref().is_none_or(|v| !nodes.contains_key(v))
            })
        {
            return Err("Isolated parasitic segment.".into());
        }
        let ground: f64 = self
            .capacitors_ff
            .iter()
            .filter(|c| c.to.is_none())
            .map(|c| c.value)
            .sum();
        let total: f64 = self.capacitors_ff.iter().map(|c| c.value).sum();
        let tol = 1e-6 + 0.002 * total;
        if ground > self.capacitance_ff + tol || total + tol < self.capacitance_ff {
            return Err("Net capacitance outside ground and full coupling totals.".into());
        }
        Ok(())
    }
    pub fn describe(&self) -> String {
        let mut rows = vec![format!(
            "{} endpoints · {:.5} fF reported · {:.5} Ω sum of all branches",
            self.pins.len(),
            self.capacitance_ff,
            self.series_sum()
        )];
        for (unit, list) in [("Ω", &self.resistors_ohm), ("fF", &self.capacitors_ff)] {
            for x in list.iter().take(32) {
                rows.push(format!(
                    "L{} · {} → {} · {:.6} {unit}",
                    x.line,
                    x.from,
                    x.to.as_deref().unwrap_or("ground"),
                    x.value
                ))
            }
        }
        rows.join("\n")
    }
}
pub type Parasitics = BTreeMap<String, Network>;

fn value(word: &str, scale: f64) -> Result<f64, String> {
    let v = word
        .parse::<f64>()
        .map_err(|_| format!("Use a single SPEF value, found {word}."))?
        * scale;
    if !(0.0..=1e15).contains(&v) {
        return Err("Out of range or negative parasitic.".into());
    }
    Ok(v)
}
fn unit(words: &[&str], cap: bool) -> Result<f64, String> {
    let [_, v, u] = words else {
        return Err("Use a declared SPEF scale and unit.".into());
    };
    let scale = match (cap, u.to_ascii_uppercase().as_str()) {
        (true, "PF") | (false, "KOHM") => 1000.,
        (true, "FF") | (false, "OHM") => 1.,
        _ => return Err(format!("Unsupported SPEF unit {u}.")),
    };
    let scale = value(v, scale)?;
    if scale == 0. {
        return Err("Zero SPEF unit.".into());
    }
    Ok(scale)
}
fn resolve(raw: &str, dict: &BTreeMap<String, String>, sep: char) -> Result<String, String> {
    let (name, pin) = raw
        .split_once(sep)
        .map_or((raw, None), |(i, p)| (i, Some(p)));
    let name = if name.starts_with('*') {
        dict.get(name)
            .ok_or_else(|| format!("Unresolved SPEF name {name}."))?
            .as_str()
    } else {
        name
    };
    if name.len() > 160 || pin.is_some_and(|p| p.len() > 160) {
        return Err("Use short SPEF node names.".into());
    }
    let mut out = name.replace('\\', "");
    if let Some(pin) = pin {
        out.push(sep);
        out.push_str(&pin.replace('\\', ""))
    }
    Ok(out)
}
pub fn parse(src: &str) -> Result<Parasitics, String> {
    if src.len() > 32 * 1024 * 1024 {
        return Err("Limit SPEF to 32 MiB.".into());
    }
    let mut dict = BTreeMap::new();
    let (mut design, mut format, mut sep, mut cap, mut res) = (false, false, ':', None, None);
    let mut active = None::<(String, Network)>;
    let mut result = BTreeMap::new();
    let mut section = "";
    let mut elements = 0;
    for (i, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let words = line.split_whitespace().collect::<Vec<_>>();
        let cmd = words[0];
        let bad = || format!("Unsupported or truncated SPEF at line {}.", i + 1);
        if cmd == "*END" {
            let (name, net) = active.take().ok_or_else(bad)?;
            if result.insert(name, net).is_some() {
                return Err(bad());
            }
            section = "";
            continue;
        }
        if let Some((_, net)) = &mut active {
            let node = |k: &str| resolve(k, &dict, sep);
            match cmd {
                "*CONN" | "*CAP" | "*RES" => section = cmd,
                "*I" | "*P" if section == "*CONN" => {
                    let label = node(words.get(1).ok_or_else(bad)?)?;
                    let end = if cmd == "*I" {
                        let (inst, pin) = label.rsplit_once(sep).ok_or_else(bad)?;
                        End::new(inst, pin)
                    } else {
                        End::new("PIN", &label)
                    };
                    if net.pins.insert(end, label).is_some() {
                        return Err(bad());
                    }
                }
                "*N" if section == "*CONN" => {}
                _ if matches!(section, "*CAP" | "*RES") => {
                    elements += 1;
                    if elements > 500_000 || cmd.parse::<u32>().is_err() {
                        return Err(bad());
                    }
                    let resistance = section == "*RES";
                    let (from, to, v) = match words.as_slice() {
                        [_, a, b, v] => (node(a)?, Some(node(b)?), *v),
                        [_, a, v] if !resistance => (node(a)?, None, *v),
                        _ => return Err(bad()),
                    };
                    let value = value(v, if resistance { res } else { cap }.ok_or_else(bad)?)?;
                    let seg = Segment {
                        from,
                        to,
                        value,
                        line: i + 1,
                    };
                    if resistance {
                        net.resistors_ohm.push(seg)
                    } else {
                        net.capacitors_ff.push(seg)
                    }
                }
                _ => return Err(bad()),
            }
            continue;
        }
        match cmd {
            "*SPEF" => format = true,
            "*DESIGN" => design = words.get(1).is_some_and(|v| v.trim_matches('"') == TOP),
            "*DELIMITER" => {
                sep = match words.get(1).copied() {
                    Some(":") => ':',
                    Some("/") => '/',
                    Some("|") => '|',
                    _ => return Err(bad()),
                }
            }
            "*C_UNIT" if cap.is_none() => cap = Some(unit(&words, true)?),
            "*R_UNIT" if res.is_none() => res = Some(unit(&words, false)?),
            "*NAME_MAP" | "*PORTS" => section = cmd,
            "*D_NET" => {
                let [_, name, c] = words.as_slice() else {
                    return Err(bad());
                };
                if !design || !format || cap.is_none() || res.is_none() || result.len() > 32768 {
                    return Err(bad());
                }
                let capacitance_ff = value(c, cap.ok_or_else(bad)?)?;
                active = Some((
                    resolve(name, &dict, sep)?,
                    Network {
                        capacitance_ff,
                        ..Default::default()
                    },
                ));
                section = "";
            }
            _ if section == "*NAME_MAP" => {
                let [k, v] = words.as_slice() else {
                    return Err(bad());
                };
                if k.strip_prefix('*')
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_none()
                    || dict.len() >= 100_000
                    || dict.insert((*k).into(), (*v).into()).is_some()
                {
                    return Err(bad());
                }
            }
            _ if !result.is_empty()
                || matches!(cmd, "*R_NET" | "*CAP" | "*RES" | "*C_UNIT" | "*R_UNIT") =>
            {
                return Err(bad());
            }
            _ => {}
        }
    }
    if !design || !format || result.is_empty() || active.is_some() {
        return Err("SPEF names the wrong design or is incomplete.".into());
    }
    Ok(result)
}
pub fn compare(layout: &Layout, parasitics: &Parasitics) -> Vec<String> {
    let mut differences = vec![];
    for (id, net) in &layout.nets {
        if net.supply {
            continue;
        }
        let Some(rc) = parasitics.get(id) else {
            differences.push(format!("No extracted network for {id}."));
            continue;
        };
        if rc.pins.keys().ne(net.ends.iter()) {
            differences.push(format!("{id} · SPEF terminal set differs from DEF."));
        }
        if let Err(e) = rc.connected() {
            differences.push(format!("{id} · {e}"))
        }
    }
    for id in parasitics.keys().filter(|k| !layout.nets.contains_key(*k)) {
        differences.push(format!("SPEF contains unexpected {id}."))
    }
    differences
}
