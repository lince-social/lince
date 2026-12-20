//! Read the placed and connected subset of the routed DEF. Coordinates
//! in a component's master are transformed into die space only after its
//! exact instance and orientation have been identified.
pub mod wiring;
use super::{
    gates::{Gate, Plan},
    geometry::{Rect, XY},
    library::Technology,
    *,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub cell: String,
    pub origin: XY,
    pub orientation: String,
}
impl Instance {
    pub fn at(&self, [w, h]: XY, [x, y]: XY) -> Result<XY, String> {
        if x > w || y > h {
            return Err("Point outside master.".into());
        }
        let v = match self.orientation.as_str() {
            "N" => [x, y],
            "S" => [w - x, h - y],
            "W" => [h - y, x],
            "E" => [y, w - x],
            "FN" => [w - x, y],
            "FS" => [x, h - y],
            "FW" => [y, x],
            "FE" => [h - y, w - x],
            _ => return Err(format!("Unknown orientation {}.", self.orientation)),
        };
        Ok([
            self.origin[0].checked_add(v[0]).ok_or("X overflow.")?,
            self.origin[1].checked_add(v[1]).ok_or("Y overflow.")?,
        ])
    }
    pub fn transform(&self, size: XY, r: Rect) -> Result<Rect, String> {
        let a = self.at(size, r.lo)?;
        let b = self.at(size, r.hi)?;
        Ok(Rect {
            lo: [0, 1].map(|i| a[i].min(b[i])),
            hi: [0, 1].map(|i| a[i].max(b[i])),
        })
    }
    pub fn bounds(&self, size: XY) -> Result<Rect, String> {
        self.transform(
            size,
            Rect {
                lo: [0, 0],
                hi: size,
            },
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct End {
    pub instance: String,
    pub pin: String,
}
impl End {
    pub fn new(instance: &str, pin: &str) -> Self {
        Self {
            instance: instance.into(),
            pin: pin.into(),
        }
    }
    pub fn key(&self) -> String {
        format!("{}.{}", self.instance, self.pin)
    }
}
#[derive(Clone, Debug)]
pub struct Net {
    pub ends: BTreeSet<End>,
    pub supply: bool,
    pub route: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct Port {
    pub net: String,
    pub contacts: Vec<geometry::Shape>,
}
#[derive(Clone, Debug)]
pub struct Layout {
    pub dbu: u32,
    pub die: Rect,
    pub components: BTreeMap<String, Instance>,
    pub pins: BTreeMap<String, Port>,
    pub nets: BTreeMap<String, Net>,
    pub connected: BTreeMap<End, String>,
}
pub(super) fn nm(v: &str, dbu: u32) -> Result<u32, String> {
    let value = v
        .parse::<u64>()
        .map_err(|_| format!("Invalid nonnegative coordinate {v}."))?;
    let n = value.checked_mul(1000).ok_or("Coordinate overflow.")?;
    if dbu == 0 || n % u64::from(dbu) != 0 || n / u64::from(dbu) > 1_000_000_000 {
        return Err(format!("Coordinate {v} is outside the integer nm subset."));
    }
    Ok((n / u64::from(dbu)) as u32)
}
fn point(t: &[&str], dbu: u32) -> Result<XY, String> {
    match t {
        ["(", x, y, ")", ..] => Ok([nm(x, dbu)?, nm(y, dbu)?]),
        _ => Err("Expected DEF coordinates.".into()),
    }
}
fn position(t: &[&str], dbu: u32) -> Result<(XY, String), String> {
    let i = t
        .iter()
        .position(|p| matches!(*p, "PLACED" | "FIXED" | "COVER"))
        .ok_or("Missing placed or fixed location.")?;
    let at = point(&t[i + 1..], dbu)?;
    Ok((at, t.get(i + 5).ok_or("Missing orientation.")?.to_string()))
}
fn section<'a>(data: &'a [&'a str], name: &str) -> Result<Vec<&'a [&'a str]>, String> {
    let Some(first) = data
        .windows(3)
        .position(|v| v[0] == name && v[2] == ";" && v[1].parse::<usize>().is_ok())
    else {
        return Err(format!("Missing DEF {name} section."));
    };
    let required = data[first + 1]
        .parse::<usize>()
        .map_err(|e| e.to_string())?;
    if required > 32768 {
        return Err(format!("Use fewer {name}."));
    }
    let mut rows = vec![];
    let mut s = &data[first + 3..];
    while let Some(&"-") = s.first() {
        let end = s
            .iter()
            .position(|v| *v == ";")
            .ok_or_else(|| format!("Unterminated {name} row."))?;
        if end < 2 || rows.len() >= required {
            return Err(format!("Unexpected {name} row."));
        }
        rows.push(&s[1..end]);
        s = &s[end + 1..]
    }
    if rows.len() != required || !s.starts_with(&["END", name]) {
        return Err(format!("Incomplete DEF {name}."));
    }
    Ok(rows)
}
fn value<'a>(t: &[&'a str], field: &str) -> Result<&'a str, String> {
    t.windows(2)
        .find(|v| v[0] == field)
        .map(|v| v[1])
        .ok_or_else(|| format!("Missing DEF {field}."))
}

impl Layout {
    pub fn read(def: &str, t: &Technology, plan: &Plan) -> Result<Self, String> {
        if def.len() > 32 * 1024 * 1024 {
            return Err("Limit small block DEF to 32 MiB.".into());
        }
        plan.library.check()?;
        let flat = def
            .lines()
            .map(|l| l.split('#').next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(" ")
            .replace(';', " ; ")
            .replace('(', " ( ")
            .replace(')', " ) ")
            .replace("\\[", "[")
            .replace("\\]", "]");
        let tokens = flat.split_whitespace().take(2_000_001).collect::<Vec<_>>();
        if tokens.len() > 2_000_000
            || value(&tokens, "DESIGN")? != TOP
            || !tokens.ends_with(&["END", "DESIGN"])
        {
            return Err("Use a complete routed lince_top DEF within two million tokens.".into());
        }
        let dbu = value(&tokens, "MICRONS")?
            .parse::<u32>()
            .map_err(|e| e.to_string())?;
        if dbu != t.kit.dbu_per_um {
            return Err("DEF units differ from the process.".into());
        }
        let i = tokens
            .iter()
            .position(|n| *n == "DIEAREA")
            .ok_or("Missing die outline.")?;
        let die = Rect {
            lo: point(&tokens[i + 1..], dbu)?,
            hi: point(tokens.get(i + 5..).ok_or("Incomplete die.")?, dbu)?,
        };
        die.check()?;
        if tokens.get(i + 9) != Some(&";") {
            return Err("Use one rectangular die.".into());
        }
        let mut components = BTreeMap::new();
        for row in section(&tokens, "COMPONENTS")? {
            let name = row[0];
            let cell = *row.get(1).ok_or("Missing DEF master.")?;
            let (origin, orientation) = position(row, dbu)?;
            let part = Instance {
                cell: cell.into(),
                origin,
                orientation,
            };
            let c = t
                .models
                .circuits
                .get(cell)
                .ok_or_else(|| format!("Provide the circuit view of inserted cell {cell}."))?;
            let bounds = part.bounds([c.width_nm, c.height_nm])?;
            if !die.encloses(&bounds, 0) || components.insert(name.to_string(), part).is_some() {
                return Err(format!("Duplicated or off-die component {name}."));
            }
        }
        for g in &plan.gates {
            if components
                .get(&g.name)
                .is_none_or(|i| i.cell != plan.library.cells[&g.function].name)
            {
                return Err(format!(
                    "Reconcile renamed, missing or remapped gate {}.",
                    g.name
                ));
            }
        }
        let mut pins = BTreeMap::new();
        for row in section(&tokens, "PINS")? {
            let name = row[0];
            let net = value(row, "NET")?.to_string();
            let routing = &t.kit.routing;
            let expected = if name == routing.power || name == routing.ground {
                None
            } else if name.starts_with("result[") {
                Some("OUTPUT")
            } else {
                Some("INPUT")
            };
            if name != net || expected.is_some_and(|dir| value(row, "DIRECTION").ok() != Some(dir))
            {
                return Err(format!(
                    "DEF terminal {name} differs from the named top-level port or direction."
                ));
            }
            let mut contacts = Vec::new();
            // PDN terminals may have several PORTs at separate origins.
            // Preserve every contact, including those not chosen for a bond.
            for port in row.split(|w| *w == "PORT").filter(|v| v.contains(&"LAYER")) {
                let (origin, orientation) = position(port, dbu)?;
                let mut i = 0;
                while let Some(offset) = port[i..].iter().position(|w| *w == "LAYER") {
                    i += offset;
                    let j = port[i + 1..]
                        .iter()
                        .position(|w| *w == "LAYER")
                        .map_or(port.len(), |n| i + 1 + n);
                    let layer = value(&port[i..j], "LAYER")?.to_string();
                    let rect = pin_shape(&port[i..j], dbu, origin, &orientation)?;
                    if !die.encloses(&rect, 0)
                        || !t.stack.conductor(&layer)
                        || contacts.len() >= 4096
                    {
                        return Err(format!("Review {name} geometry on {layer}."));
                    }
                    contacts.push(geometry::Shape { layer, rect });
                    i = j;
                }
            }
            if contacts.is_empty()
                || row.contains(&"POLYGON")
                || row.contains(&"VIA")
                || pins
                    .insert(name.to_string(), Port { net, contacts })
                    .is_some()
            {
                return Err(format!("Duplicated, off-die or unknown pin {name}."));
            }
        }
        let mut nets = BTreeMap::new();
        let mut connected = BTreeMap::new();
        for kind in ["NETS", "SPECIALNETS"] {
            let supply = kind == "SPECIALNETS";
            for row in section(&tokens, kind)? {
                let name = row[0];
                let mut tail = &row[1..];
                let mut ends = BTreeSet::new();
                while let ["(", inst, pin, ")", rest @ ..] = tail {
                    let end = End::new(inst, pin);
                    if *inst == "PIN" {
                        if pins.get(*pin).is_none_or(|p| p.net != name) {
                            return Err(format!("Missing DEF terminal {name} · {pin}."));
                        }
                    } else if !components.contains_key(*inst) && !(supply && *inst == "*") {
                        return Err(format!("Unknown DEF instance {inst}."));
                    }
                    if !ends.insert(end.clone())
                        || connected.insert(end.clone(), name.to_string()).is_some()
                    {
                        return Err(format!("Repeated terminal {}.", end.key()));
                    }
                    tail = rest;
                }
                if !supply && ends.len() < 2 || !tail.contains(&"ROUTED") {
                    return Err(format!("Incomplete route {name}."));
                }
                let net = Net {
                    ends,
                    supply,
                    route: tail.iter().map(|v| (*v).into()).collect(),
                };
                if nets.insert(name.to_string(), net).is_some() {
                    return Err(format!("Duplicate routed net {name}."));
                }
            }
        }
        for name in [&t.kit.routing.power, &t.kit.routing.ground] {
            if nets.get(name).is_none_or(|net| !net.supply) {
                return Err(format!("Missing power distribution on {name}."));
            }
        }
        Ok(Self {
            dbu,
            die,
            components,
            pins,
            nets,
            connected,
        })
    }
    pub fn describe(&self, g: &Gate, t: &Technology) -> Result<String, String> {
        let part = self.components.get(&g.name).ok_or("No instance.")?;
        let cell = &t.models.circuits[&part.cell];
        let mut lines = vec![format!(
            "DEF {} {} at {:?} nm · orientation {}",
            g.name, part.cell, part.origin, part.orientation
        )];
        for pin in cell.inputs.iter().chain([&cell.output]) {
            let end = End::new(&g.name, pin);
            let n = self
                .connected
                .get(&end)
                .ok_or_else(|| format!("No physical connection to {}.", end.key()))?;
            let net = &self.nets[n];
            lines.push(format!(
                "{} on {n} · {} ends · {}",
                end.key(),
                net.ends.len(),
                net.route
                    .iter()
                    .take(22)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        Ok(lines.join("\n"))
    }
}

fn pin_shape(row: &[&str], dbu: u32, origin: XY, orient: &str) -> Result<Rect, String> {
    let mut indices = row
        .iter()
        .enumerate()
        .filter(|(_, k)| **k == "LAYER")
        .map(|(i, _)| i);
    let i = indices.next().ok_or("No terminal layer.")?;
    if indices.next().is_some() {
        return Err("Select one rectangular port per top-level signal.".into());
    }
    let signed = |s: &str| -> Result<i64, String> {
        match s.strip_prefix('-') {
            Some(m) => Ok(-i64::from(nm(m, dbu)?)),
            None => Ok(i64::from(nm(s, dbu)?)),
        }
    };
    let at = |t: &[&str]| -> Result<XY, String> {
        let ["(", x, y, ")", ..] = t else {
            return Err("Use a rectangular DEF pin.".into());
        };
        let [x, y] = [signed(x)?, signed(y)?];
        let point = match orient {
            "N" => [x, y],
            "S" => [-x, -y],
            "W" => [-y, x],
            "E" => [y, -x],
            "FN" => [-x, y],
            "FS" => [x, -y],
            "FW" => [y, x],
            "FE" => [-y, -x],
            _ => return Err("Unknown pin orientation.".into()),
        };
        let add = |i: usize| {
            (i64::from(origin[i]) + point[i])
                .try_into()
                .map_err(|_| "Pin outside nm coordinates.")
        };
        Ok([add(0)?, add(1)?])
    };
    let start = i + row[i..]
        .iter()
        .position(|v| *v == "(")
        .ok_or("Missing pin corner.")?;
    let a = at(&row[start..])?;
    let b = at(row.get(start + 4..).ok_or("Missing pin corner.")?)?;
    let rect = Rect {
        lo: [0, 1].map(|i| a[i].min(b[i])),
        hi: [0, 1].map(|i| a[i].max(b[i])),
    };
    rect.check()?;
    Ok(rect)
}
