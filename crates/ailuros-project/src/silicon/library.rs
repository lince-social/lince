//! Cross-view identities and the units used at each boundary. Coordinates
//! are integral nm inside the editor. DEF is in the selected LEF database
//! units. Stream layer and datatype travel together.
pub mod template;
use super::{
    gates::Library,
    models::Models,
    process::{Process, View},
    technology::{Conditions, Kit, token},
    *,
};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Horizontal,
    Vertical,
    Local,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Material {
    Conductor {
        direction: Direction,
        sheet_ohm: f64,
        area_ff_um2: f64,
        edge_ff_um: f64,
    },
    Cut {
        joins: [String; 2],
        ohm: f64,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// Default route width or square cut side length.
    pub nominal_nm: u32,
    pub number: u16,
    pub datatype: u16,
    pub material: Material,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    pub layers: BTreeMap<String, Layer>,
    /// Each routable named via is mapped to a cut and the metal it joins.
    pub vias: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub width_nm: u32,
    pub spacing_nm: u32,
    pub enclosure_nm: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub grid_nm: u32,
    pub layers: BTreeMap<String, Rule>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Technology {
    pub kit: Kit,
    pub stack: Stack,
    pub rules: Rules,
    pub cells: Library,
    pub models: Models,
    pub operating: Vec<Conditions>,
}
fn positive(n: f64) -> bool {
    (1e-12..=1e10).contains(&n)
}
impl Stack {
    pub fn validate(&self, k: &Kit, rules: &Rules) -> Result<(), String> {
        k.check()?;
        if !(1..=128).contains(&self.layers.len())
            || self.layers.keys().ne(rules.layers.keys())
            || !(1..=1000).contains(&rules.grid_nm)
            || u64::from(rules.grid_nm) * u64::from(k.dbu_per_um) % 1000 != 0
        {
            return Err("Match the layer and rule tables and choose a grid representable in database units.".into());
        }
        let mut stream = BTreeSet::new();
        for (name, l) in &self.layers {
            let rule = &rules.layers[name];
            if !token(name)
                || l.number > 32767
                || l.datatype > 32767
                || !stream.insert((l.number, l.datatype))
                || l.nominal_nm < rule.width_nm
                || l.nominal_nm % (2 * rules.grid_nm) != 0
                || rule.width_nm == 0
                || rule.spacing_nm == 0
                || [
                    rule.width_nm,
                    rule.spacing_nm,
                    rule.enclosure_nm,
                    l.nominal_nm,
                ]
                .iter()
                .any(|n| *n > 1_000_000 || *n % rules.grid_nm != 0)
            {
                return Err(format!(
                    "Review stream identity, widths, spacing or grid on {name}."
                ));
            }
            let valid = match &l.material {
                Material::Conductor {
                    sheet_ohm,
                    area_ff_um2,
                    edge_ff_um,
                    ..
                } => {
                    rule.enclosure_nm == 0
                        && positive(*sheet_ohm)
                        && positive(*area_ff_um2)
                        && positive(*edge_ff_um)
                }
                Material::Cut { joins, ohm } => {
                    rule.enclosure_nm != 0
                        && positive(*ohm)
                        && joins[0] != joins[1]
                        && joins.iter().all(|n| self.conductor(n))
                }
            };
            if !valid {
                return Err(format!(
                    "Check the physical and electrical model of {name}."
                ));
            }
        }
        let r = &k.routing;
        for layer in [&r.first, &r.last, &r.horizontal, &r.vertical, &r.rail] {
            if !self.conductor(layer) {
                return Err(format!("Supply conductor {layer}."));
            }
        }
        for (layer, direction, width) in [
            (&r.horizontal, Direction::Horizontal, r.strap_width_um),
            (&r.vertical, Direction::Vertical, r.strap_width_um),
            (&r.rail, Direction::Horizontal, r.rail_width_um),
        ] {
            if !matches!(&self.layers[layer].material,Material::Conductor{direction:d,..} if *d==direction)
                || width * 1000. < f64::from(rules.layers[layer].width_nm)
            {
                return Err(format!("Power stripe or direction conflicts with {layer}."));
            }
        }
        for (name, cut) in &self.vias {
            if !token(name)
                || !self
                    .layers
                    .get(cut)
                    .is_some_and(|l| matches!(&l.material, Material::Cut { .. }))
            {
                return Err(format!("Bind via {name} to a cut layer."));
            }
        }
        Ok(())
    }
    pub fn conductor(&self, name: &str) -> bool {
        self.layers
            .get(name)
            .is_some_and(|l| matches!(&l.material, Material::Conductor { .. }))
    }
    pub fn summary(&self, rules: &Rules) -> String {
        self.layers.iter().map(|(n,l)|{
            let label=match &l.material{
                Material::Cut{joins,ohm}=>format!("{} to {} · {ohm} Ω",joins[0],joins[1]),
                Material::Conductor{direction,sheet_ohm,area_ff_um2,edge_ff_um}=>format!("{direction:?} · {sheet_ohm} Ω/sq · {area_ff_um2} fF/µm² · {edge_ff_um} fF/µm"),
            };
            let r=rules.layers.get(n).map(|r|format!("width {} · spacing {} · enclosure {} nm",r.width_nm,r.spacing_nm,r.enclosure_nm)).unwrap_or_else(||"missing rule".into());
            format!("{n} · stream {}/{} · {label} · {r}",l.number,l.datatype)
        }).collect::<Vec<_>>().join("\n")
    }
}
fn view<T: serde::de::DeserializeOwned>(
    s: &Session,
    p: &Process,
    c: &Selection,
    v: View,
) -> Result<T, String> {
    let file = &p.asset(c, v)?.member;
    decode(text(s, file)?.as_bytes()).map_err(|e| format!("{file} · {e}"))
}
impl Technology {
    pub fn read(s: &Session, p: &Process, c: &Selection) -> Result<Self, String> {
        p.freeze(s, c, false)?;
        let kit = Kit::read(s, p, c)?;
        let stack: Stack = view(s, p, c, View::LayerMap)?;
        let rules: Rules = view(s, p, c, View::Rules)?;
        stack.validate(&kit, &rules)?;
        let cells: Library = view(s, p, c, View::Logic)?;
        let models: Models = view(s, p, c, View::Devices)?;
        models.validate(&kit, &cells)?;
        let operating = c
            .corners
            .iter()
            .map(|n| Conditions::read(s, p, c, &kit, n))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            kit,
            stack,
            rules,
            cells,
            models,
            operating,
        })
    }
    pub fn summary(&self) -> String {
        let k = &self.kit;
        let corners = self
            .operating
            .iter()
            .map(|p| {
                format!(
                    "{} · process {} · {} V · {} °C · RC model {}",
                    p.corner, p.process_factor, p.voltage, p.temperature_c, p.extraction
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let cells = self
            .models
            .circuits
            .iter()
            .map(|(id, c)| {
                format!(
                    "{id} · {:?} ({}) → {} · {} devices · {} × {} nm",
                    c.behavior,
                    c.inputs.join(", "),
                    c.output,
                    c.transistors.len(),
                    c.width_nm,
                    c.height_nm
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{} DBU/µm · grid {} nm · {}–{} V · {}–{} °C · site {}\n{corners}\n{}\n{cells}",
            k.dbu_per_um,
            self.rules.grid_nm,
            k.voltage[0],
            k.voltage[1],
            k.temperature_c[0],
            k.temperature_c[1],
            self.cells.site,
            self.stack.summary(&self.rules)
        )
    }

    /// Verify the subset of LEF the map and geometric inspector depend on.
    /// The external reader is still authoritative for the full syntax.
    pub fn match_lef(&self, tech: &str, macros: &str) -> Result<(), String> {
        let tokens = |s: &str| {
            s.lines()
                .map(|l| l.split('#').next().unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" ")
                .replace(';', " ")
        };
        let data = tokens(tech);
        let t = data.split_whitespace().collect::<Vec<_>>();
        if t.windows(3)
            .find(|x| x[0] == "DATABASE" && x[1] == "MICRONS")
            .and_then(|w| w[2].parse::<u32>().ok())
            != Some(self.kit.dbu_per_um)
        {
            return Err("Match LEF database units to the selected kit.".into());
        }
        for (name, layer) in &self.stack.layers {
            if matches!(
                layer.material,
                Material::Conductor {
                    direction: Direction::Local,
                    ..
                }
            ) {
                continue;
            }
            let Some(n) = t.windows(2).position(|p| p[0] == "LAYER" && p[1] == name) else {
                return Err(format!("Missing LEF layer {name}."));
            };
            let end = t[n..]
                .windows(2)
                .position(|p| p[0] == "END" && p[1] == name)
                .ok_or_else(|| format!("Incomplete LEF layer {name}."))?;
            let body = &t[n..n + end];
            let expected = match layer.material {
                Material::Cut { .. } => ["TYPE", "CUT"],
                Material::Conductor {
                    direction: Direction::Horizontal,
                    ..
                } => ["DIRECTION", "HORIZONTAL"],
                Material::Conductor { .. } => ["DIRECTION", "VERTICAL"],
            };
            if matches!(layer.material, Material::Conductor { .. })
                && !body.windows(2).any(|pair| {
                    pair[0] == "WIDTH"
                        && pair[1]
                            .parse::<f64>()
                            .is_ok_and(|um| (um * 1e3 - f64::from(layer.nominal_nm)).abs() <= 1e-6)
                })
            {
                return Err(format!("Check the default routing width for {name}."));
            }
            if !body.windows(2).any(|p| p == expected) {
                return Err(format!("Review LEF type or orientation on {name}."));
            }
        }
        let data = tokens(macros);
        let t = data.split_whitespace().collect::<Vec<_>>();
        let r = &self.kit.routing;
        for id in self
            .cells
            .cells
            .values()
            .map(|x| &x.name)
            .chain([&r.clock_buffer])
        {
            let cell = self
                .models
                .circuits
                .get(id)
                .ok_or_else(|| format!("Missing circuit {id}."))?;
            let first = t
                .windows(2)
                .position(|p| p[0] == "MACRO" && p[1] == id)
                .ok_or_else(|| format!("Missing LEF macro {id}."))?;
            let count = t[first..]
                .windows(2)
                .position(|p| p[0] == "END" && p[1] == id)
                .ok_or_else(|| format!("Incomplete macro {id}."))?;
            let body = &t[first..first + count];
            let size = body
                .windows(4)
                .find(|w| w[0] == "SIZE" && w[2] == "BY")
                .ok_or_else(|| format!("Missing LEF size of {id}."))?;
            for (value, nm) in [(size[1], cell.width_nm), (size[3], cell.height_nm)] {
                if !value
                    .parse::<f64>()
                    .is_ok_and(|v| (v * 1e3 - f64::from(nm)).abs() <= 1e-6)
                {
                    return Err(format!("Review {id} dimensions in LEF and the circuit."));
                }
            }
            if !body
                .windows(2)
                .any(|p| p[0] == "SITE" && p[1] == self.cells.site)
            {
                return Err(format!("Review the placement site of {id}."));
            }
            for pin in cell
                .inputs
                .iter()
                .chain([&cell.output, &r.power, &r.ground])
            {
                if !body.windows(2).any(|p| p[0] == "PIN" && p[1] == pin) {
                    return Err(format!("No pin {id}.{pin} in LEF."));
                }
            }
        }
        Ok(())
    }
}
