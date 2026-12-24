mod pads;
pub use pads::BoardPins;
use crate::kicad::component::local_part;
use crate::kicad::sheet::{PinId, SheetFile, SheetGraph, flatten};
use crate::{Board, Design, Document, Id, Instance, MAX_COORD, Module, Net, Part, Pin, Result};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_SHEETS: usize = 256;

#[derive(Clone, Debug)]
pub struct ProjectSheet {
    files: BTreeMap<String, SheetFile>,
    root: String,
    graph: SheetGraph,
    by_label: BTreeMap<String, Vec<PinId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    pub pin: PinId,
    pub joined: BTreeSet<PinId>,
    pub left: BTreeSet<PinId>,
    pub seated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Realized {
    pub groups: Vec<BTreeSet<PinId>>,
    pub unknown: Vec<String>,
}

impl ProjectSheet {
    pub fn read(files: &BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let mut sheets = BTreeMap::new();
        for (name, bytes) in files.iter().filter(|(n, _)| n.ends_with(".kicad_sch")) {
            if sheets.len() == MAX_SHEETS {
                return Err(format!("a project is read with at most {MAX_SHEETS} sheets"));
            }
            sheets.insert(name.clone(), SheetFile::parse(name, bytes)?);
        }
        if sheets.is_empty() {
            return Err("the project has no sheet yet".into());
        }
        let projects: Vec<&String> = files.keys().filter(|n| n.ends_with(".kicad_pro")).collect();
        let root = match projects.as_slice() {
            [one] => {
                let stem = one.trim_end_matches(".kicad_pro");
                let root = format!("{stem}.kicad_sch");
                if !sheets.contains_key(&root) {
                    return Err(format!("{one} names no root sheet {root}"));
                }
                root
            }
            [] => {
                let placed: BTreeSet<&str> = sheets
                    .values()
                    .flat_map(|s| s.sheets().iter().map(|c| c.file.as_str()))
                    .collect();
                let mut roots = sheets.keys().filter(|n| !placed.contains(n.as_str()));
                match (roots.next(), roots.next()) {
                    (Some(root), None) => root.clone(),
                    _ => {
                        return Err(
                            "no project file names the root sheet, and more than one sheet is \
                             placed by none"
                                .into(),
                        );
                    }
                }
            }
            _ => return Err("the project holds more than one KiCad project file".into()),
        };
        let graph = flatten(&sheets, &root)?;
        let mut sheet = ProjectSheet {
            files: sheets,
            root,
            graph,
            by_label: BTreeMap::new(),
        };
        let every: Vec<PinId> = sheet
            .graph
            .groups
            .iter()
            .flatten()
            .chain(&sheet.graph.dangling)
            .chain(&sheet.graph.open)
            .cloned()
            .collect();
        for pin in every {
            if let Some(label) = sheet.label(&pin) {
                sheet.by_label.entry(label).or_default().push(pin);
            }
        }
        Ok(sheet)
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn at(&self,path:&str)->Option<&SheetFile>{
        let mut sheet=self.files.get(&self.root)?;
        for id in path.split('/').filter(|p|!p.is_empty()){
            let child=sheet.sheets().iter().find(|ch|ch.uuid==id)?;
            sheet=self.files.get(&child.file)?;
        }
        Some(sheet)
    }
    pub fn instance_path<'a>(&self, path: &'a str) -> &'a str {
        let Some(root) = self.files.get(&self.root).map(|s| s.uuid()).filter(|s| !s.is_empty()) else {
            return path;
        };
        match path.strip_prefix('/').and_then(|p| p.strip_prefix(root)) {
            Some("") => "/",
            Some(tail) if tail.starts_with('/') => tail,
            _ => path,
        }
    }

    pub fn placed_pin(&self, pin: &PinId) -> Option<&PinId> {
        pin.path.strip_prefix('/')?;
        let mut id = pin.clone();
        id.path = self.instance_path(&pin.path).to_owned();
        let label = self.label(&id)?;
        self.by_label.get(&label)?.iter().find(|p| **p == id)
    }

    pub fn drawing(&self, pin: &PinId) -> Option<&SheetFile> {
        self.at(&self.placed_pin(pin)?.path)
    }

    pub fn references(&self) -> BTreeSet<String> {
        self.by_label.values().flatten().filter_map(|pin| self.reference(pin)).collect()
    }

    pub fn placements_of(&self, drawing: &str, symbol: &str) -> usize {
        self.by_label.values().flatten()
            .filter(|p| p.symbol == symbol)
            .map(|p| p.path.as_str()).collect::<BTreeSet<_>>()
            .into_iter().filter(|path| self.at(path).is_some_and(|s| s.source().file()==drawing))
            .count()
    }

    pub fn graph(&self) -> &SheetGraph {
        &self.graph
    }

    pub fn net_names(&self) -> BTreeSet<String> {
        self.graph.net_names.values().flatten().cloned().collect()
    }

    pub fn reference(&self, pin: &PinId) -> Option<String> {
        let f=self.at(&pin.path)?;
        let symbol = f.symbol_by_uuid(&pin.symbol)?;
        let root_uuid = self.files.get(&self.root).map(SheetFile::uuid).unwrap_or("");
        let tail = if pin.path == "/" { "" } else { pin.path.as_str() };
        let full = format!("/{root_uuid}{tail}");
        let annotated = symbol
            .instances
            .iter()
            .find(|i| i.path == full || (pin.path == "/" && i.path == "/"))
            .map(|i| i.reference.clone());
        Some(annotated.unwrap_or_else(|| symbol.reference.clone()))
    }

    pub fn label(&self, pin: &PinId) -> Option<String> {
        self.reference(pin).map(|r| format!("{r}.{}", pin.number))
    }

    pub fn terminal(&self, label: &str) -> Result<&PinId> {
        match self.by_label.get(label).map(Vec::as_slice) {
            Some([one]) => Ok(one),
            Some([]) | None => Err(format!("the sheet has no terminal {label}")),
            Some(_) => Err(format!(
                "{label} names more than one terminal of the sheet; annotate the sheet first"
            )),
        }
    }

    pub fn intended(&self) -> Vec<BTreeSet<PinId>> {
        let mut groups: Vec<BTreeSet<_>> = self.graph.groups.iter()
            .map(|g| g.iter().filter(|pin| self.reference(pin).is_some()).cloned().collect())
            .filter(|group: &BTreeSet<_>| !group.is_empty())
            .collect();
        groups.sort();
        groups
    }

    pub fn realized(&self, groups: &[BTreeSet<String>]) -> Realized {
        let mut out = Realized::default();
        for group in groups {
            let mut pins = BTreeSet::new();
            for label in group {
                match self.terminal(label) {
                    Ok(pin) => {
                        pins.insert(pin.clone());
                    }
                    Err(why) => out.unknown.push(why),
                }
            }
            if !pins.is_empty() {
                out.groups.push(pins);
            }
        }
        out.groups.sort_by(|a, b| a.iter().next().cmp(&b.iter().next()));
        out
    }
}

pub fn compare(intended: &[BTreeSet<PinId>], actual: &[BTreeSet<PinId>]) -> Vec<Divergence> {
    let index = |groups: &[BTreeSet<PinId>]| -> BTreeMap<PinId, usize> {
        groups
            .iter()
            .enumerate()
            .flat_map(|(i, g)| g.iter().map(move |p| (p.clone(), i)))
            .collect()
    };
    let (in_sheet, in_bench) = (index(intended), index(actual));
    let mates = |groups: &[BTreeSet<PinId>], at: Option<&usize>, pin: &PinId| -> BTreeSet<PinId> {
        at.map(|i| groups[*i].iter().filter(|p| *p != pin).cloned().collect())
            .unwrap_or_default()
    };
    let every: BTreeSet<&PinId> = in_sheet.keys().chain(in_bench.keys()).collect();
    let mut out = Vec::new();
    for pin in every {
        let drawn = mates(intended, in_sheet.get(pin), pin);
        let wired = mates(actual, in_bench.get(pin), pin);
        let seated = in_bench.contains_key(pin);
        if drawn != wired || !seated {
            out.push(Divergence {
                pin: pin.clone(),
                joined: wired.difference(&drawn).cloned().collect(),
                left: drawn.difference(&wired).cloned().collect(),
                seated,
            });
        }
    }
    out
}

#[derive(Debug)]
pub struct Projection {
    pub document: Document,
    pub pins: BTreeMap<PinId, Pin>,
    pub terminals: BTreeMap<Pin, PinId>,
    pub occurrences: BTreeMap<Id, SheetOccurrence>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetOccurrence {
    pub sheet_path: String,
    pub reference: String,
    pub symbols: BTreeSet<String>,
}

impl Projection {
    pub fn instance(&self, sheet_path: &str, symbol: &str) -> Option<Id> {
        self.occurrences
            .iter()
            .find(|(_, o)| o.sheet_path == sheet_path && o.symbols.contains(symbol))
            .map(|(&id, _)| id)
    }

    pub fn instance_named(&self, reference: &str) -> Option<Id> {
        let mut found = self
            .occurrences
            .iter()
            .filter(|(_, o)| o.reference == reference)
            .map(|(&id, _)| id);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    pub fn pin_named(&self, reference: &str, number: &str) -> Option<Pin> {
        let occurrence = &self.occurrences[&self.instance_named(reference)?];
        self.pins
            .iter()
            .find(|(sheet, _)| {
                sheet.path == occurrence.sheet_path
                    && sheet.number == number
                    && occurrence.symbols.contains(&sheet.symbol)
            })
            .map(|(_, &pin)| pin)
    }

    pub fn sheet_groups(&self) -> Vec<BTreeSet<PinId>> {
        let mut groups: Vec<BTreeSet<PinId>> = self
            .document
            .design()
            .nets
            .values()
            .map(|net| {
                self.pins
                    .iter()
                    .filter(|(_, pin)| net.pins.contains(pin))
                    .map(|(sheet, _)| sheet.clone())
                    .collect()
            })
            .collect();
        groups.sort();
        groups
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPart {
    pub reference: String,
    pub symbol: String,
    pub footprint: String,
    pub path: String,
    pub pins: BTreeMap<String, PinId>,
}

struct Occurrence {
    reference: String,
    lib_id: String,
    footprint: String,
    schematic_at: crate::Point,
    rotation_mdeg: i32,
    properties: BTreeMap<String, String>,
    pins: BTreeMap<String, PinId>,
}

impl ProjectSheet {
    fn occurrences(&self) -> Result<BTreeMap<(String, String), Occurrence>> {
        let mut occurrences: BTreeMap<(String, String), Occurrence> = BTreeMap::new();
        let every = self
            .graph
            .groups
            .iter()
            .flatten()
            .chain(&self.graph.dangling)
            .chain(&self.graph.open);
        for pin in every {
            let Some(reference) = self.reference(pin) else {
                continue;
            };
            let symbol = self.at(&pin.path).and_then(|f|f.symbol_by_uuid(&pin.symbol))
                .ok_or_else(|| format!("{reference}: its symbol is not in the sheet"))?;
            let footprint = symbol.footprint.clone().unwrap_or_default();
            let occurrence = occurrences
                .entry((pin.path.clone(), reference.clone()))
                .or_insert_with(|| Occurrence {
                    reference: reference.clone(),
                    lib_id: symbol.lib_id.clone(),
                    footprint: footprint.clone(),
                    schematic_at: symbol.at,
                    rotation_mdeg: symbol.rotation_mdeg,
                    properties: BTreeMap::new(),
                    pins: BTreeMap::new(),
                });
            if occurrence.lib_id != symbol.lib_id || occurrence.footprint != footprint {
                return Err(format!("{reference}: its units name different symbols or footprints"));
            }
            for property in &symbol.properties {
                let value = if property.key == "Reference" { &reference } else { &property.value };
                if let Some(previous) = occurrence.properties.get(&property.key) {
                    if previous != value {
                        return Err(format!(
                            "{reference}: its units disagree on property {}", property.key
                        ));
                    }
                } else {
                    occurrence.properties.insert(property.key.clone(), value.clone());
                }
            }
            occurrence.pins.insert(pin.number.clone(), pin.clone());
        }
        Ok(occurrences)
    }

    pub fn parts(&self) -> Result<Vec<SheetPart>> {
        Ok(self
            .occurrences()?
            .into_values()
            .filter_map(|o| {
                let first = o.pins.values().next()?.clone();
                let path = if first.path == "/" {
                    format!("/{}", first.symbol)
                } else {
                    format!("{}/{}", first.path.trim_end_matches('/'), first.symbol)
                };
                Some(SheetPart {
                    reference: o.reference,
                    symbol: o.lib_id,
                    footprint: o.footprint,
                    path,
                    pins: o.pins,
                })
            })
            .collect())
    }
}

impl ProjectSheet {
    pub fn project(&self, files: &BTreeMap<String, Vec<u8>>, id: Id) -> Result<Projection> {
        let occurrences = self.occurrences()?;

        let mut parts: BTreeMap<(String, String), (Id, Part)> = BTreeMap::new();
        for o in occurrences.values() {
            let key = (o.lib_id.clone(), o.footprint.clone());
            if parts.contains_key(&key) {
                continue;
            }
            let part = local_part(files, &o.lib_id, &o.footprint)
                .map_err(|why| format!("{}: {why}", o.reference))?;
            let id = parts.len() as Id + 1;
            parts.insert(key, (id, part));
        }

        let mut design = Design {
            parts: BTreeMap::new(),
            instances: BTreeMap::new(),
            modules: BTreeMap::from([(
                1,
                Module {
                    parent: None,
                    ports: BTreeMap::new(),
                },
            )]),
            nets: BTreeMap::new(),
            wires: BTreeMap::new(),
            board: Board {
                min: [-MAX_COORD / 2, -MAX_COORD / 2],
                max: [MAX_COORD / 2, MAX_COORD / 2],
                copper: BTreeMap::new(),
            },
        };
        let mut pins = BTreeMap::new();
        let mut named = BTreeMap::new();
        let mut instances = BTreeMap::new();
        for (n, ((sheet_path, _), o)) in occurrences.iter().enumerate() {
            let (part_id, part) = &parts[&(o.lib_id.clone(), o.footprint.clone())];
            design.parts.insert(*part_id, part.clone());
            let instance = n as Id + 1;
            let mut placed = Instance::placed(
                *part_id,
                1,
                o.reference.clone(),
                o.schematic_at,
                o.schematic_at,
            ).turned_on_sheet(o.rotation_mdeg);
            placed.properties.clone_from(&o.properties);
            design.instances.insert(instance, placed);
            instances.insert(
                instance,
                SheetOccurrence {
                    sheet_path: sheet_path.clone(),
                    reference: o.reference.clone(),
                    symbols: o.pins.values().map(|p| p.symbol.clone()).collect(),
                },
            );
            for (&terminal, t) in &part.terminals {
                for number in t.symbol_pins() {
                    if let Some(sheet_pin) = o.pins.get(number) {
                        pins.insert(sheet_pin.clone(), Pin { instance, terminal });
                    }
                }
                if let Some(sheet_pin) = o.pins.get(&t.pin) {
                    named.insert(Pin { instance, terminal }, sheet_pin.clone());
                }
            }
        }
        for (index, group) in self.graph.groups.iter().enumerate() {
            let members: BTreeSet<Pin> =
                group.iter().filter_map(|p| pins.get(p).copied()).collect();
            if members.is_empty() {
                continue;
            }
            let name = self
                .graph
                .net_names
                .get(&index)
                .and_then(|n| {
                    n.iter().min_by_key(|label| label.starts_with('/')).cloned()
                })
                .unwrap_or_else(|| format!("Net-{}", index + 1));
            design.nets.insert(
                index as Id + 1,
                Net {
                    name,
                    pins: members,
                },
            );
        }
        Ok(Projection {
            document: Document::new(id, design)?,
            pins,
            terminals: named,
            occurrences: instances,
        })
    }
}