//! One project's circuit read twice and compared by persistent pin identity (Ailuros 10, "Build a
//! sheet graph from pin anchors, junctions, labels and hierarchy. Build another graph solely from
//! occupied holes and conductive paths. Compare partitions by persistent pin identity.").
//!
//! [`ProjectSheet`] reads the KiCad sources of a project as they stand (keyed by their name inside
//! the KiCad project, `divider.kicad_sch`, `pods/pod.kicad_sch` …), finds the root sheet and
//! flattens the hierarchy with [`flatten`]: the **intended** graph, from pin anchors, wires,
//! junctions, labels and sheet ports. Every terminal is a [`PinId`] (sheet instance path, symbol
//! UUID, pin number), which survives renaming, moving and rerouting.
//!
//! The **actual** graph is built elsewhere, solely from occupied holes and conductive paths: the
//! bench's conductive groups name each lead as `REF.PIN` the way a builder reads the part. Those
//! names are resolved here to the same [`PinId`]s through the sheet's own annotation, once, and a
//! lead the sheet does not have is reported by name rather than dropped. [`compare`] then works on
//! identities alone: no net name and no reference decides membership.
//!
//! [`ProjectSheet::project`] states the same sheet as the [`Document`] the prototype and wiring
//! readers take: a read-only [`Projection`], rebuilt from the sources and never saved.
//!
//! Nothing here edits anything. Sheet edits go through [`crate::kicad::edit`], the KiCad writer.

mod pads;
pub use pads::BoardPins;
use crate::kicad::component::local_part;
use crate::kicad::sheet::{PinId, SheetFile, SheetGraph, flatten};
use crate::{Board, Design, Document, Id, Instance, MAX_COORD, Module, Net, Part, Pin, Result};
use std::collections::{BTreeMap, BTreeSet};

/// The most sheet files one project is read with.
pub const MAX_SHEETS: usize = 256;

/// A project's sheet hierarchy, read and flattened once.
#[derive(Clone, Debug)]
pub struct ProjectSheet {
    files: BTreeMap<String, SheetFile>,
    root: String,
    graph: SheetGraph,
    /// `REF.PIN` to terminal, for every terminal of the flattened design.
    by_label: BTreeMap<String, Vec<PinId>>,
}

/// One terminal whose group differs between two partitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// The terminal.
    pub pin: PinId,
    /// Terminals it is joined to in the actual graph and not in the intended one.
    pub joined: BTreeSet<PinId>,
    /// Terminals it is joined to in the intended graph and not in the actual one.
    pub left: BTreeSet<PinId>,
    /// Whether the actual graph seats this terminal at all: an unseated lead is in no group.
    pub seated: bool,
}

/// The actual graph, resolved to sheet terminals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Realized {
    /// The conductive groups, by terminal identity, ordered by their smallest terminal.
    pub groups: Vec<BTreeSet<PinId>>,
    /// Leads the bench names that the sheet does not have, with why.
    pub unknown: Vec<String>,
}

impl ProjectSheet {
    /// Read every `.kicad_sch` of `files` and flatten the hierarchy from the root sheet.
    ///
    /// The root is the sheet named after the project file (`divider.kicad_pro` →
    /// `divider.kicad_sch`); a project with no project file must have exactly one sheet that no
    /// other sheet places. A sheet that does not parse refuses the whole read, by its file.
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

    /// The root sheet's file name.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Resolve a file by occurrence path, allowing the same drawing to be
    /// placed more than once and a fork to keep its local symbol identities.
    pub fn at(&self,path:&str)->Option<&SheetFile>{
        let mut sheet=self.files.get(&self.root)?;
        for id in path.split('/').filter(|p|!p.is_empty()){
            let child=sheet.sheets().iter().find(|ch|ch.uuid==id)?;
            sheet=self.files.get(&child.file)?;
        }
        Some(sheet)
    }
    /// The same instance can be written with or without the root UUID.
    /// Apply this to both sheet paths and paths ending in a placement UUID.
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

    /// Look up the exact pin of this instance. KiCad can include the root
    /// UUID in a path. The flattened graph always starts at `/`.
    pub fn placed_pin(&self, pin: &PinId) -> Option<&PinId> {
        pin.path.strip_prefix('/')?;
        let mut id = pin.clone();
        id.path = self.instance_path(&pin.path).to_owned();
        let label = self.label(&id)?;
        self.by_label.get(&label)?.iter().find(|p| **p == id)
    }

    /// UUIDs inside a drawing are reused by all its placements, and a
    /// fork can keep those UUIDs in a different file.
    pub fn drawing(&self, pin: &PinId) -> Option<&SheetFile> {
        self.at(&self.placed_pin(pin)?.path)
    }

    /// Reference designators already in use, including the annotations of
    /// every placed child, even for parts with no physical leads seated yet.
    pub fn references(&self) -> BTreeSet<String> {
        self.by_label.values().flatten().filter_map(|pin| self.reference(pin)).collect()
    }

    /// Count placements of this drawing that carry the given symbol.
    /// Multiple units and pins of one placement count once.
    pub fn placements_of(&self, drawing: &str, symbol: &str) -> usize {
        self.by_label.values().flatten()
            .filter(|p| p.symbol == symbol)
            .map(|p| p.path.as_str()).collect::<BTreeSet<_>>()
            .into_iter().filter(|path| self.at(path).is_some_and(|s| s.source().file()==drawing))
            .count()
    }

    /// The intended graph.
    pub fn graph(&self) -> &SheetGraph {
        &self.graph
    }

    /// The sheet's actual net names: every label text that names a group of terminals, as
    /// [`SheetGraph::net_names`] states it. A group no label names has no name a builder could
    /// refer to, so it adds none; a label that touches no terminal names no net of the circuit.
    pub fn net_names(&self) -> BTreeSet<String> {
        self.graph.net_names.values().flatten().cloned().collect()
    }

    /// The symbol instance a terminal belongs to, with the reference its sheet instance gives it.
    /// A sheet port (a terminal of a placed sub-sheet) has no reference and answers `None`.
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

    /// How a builder reads a terminal: `REF.PIN`. A sub-sheet port has no reference: `None`.
    pub fn label(&self, pin: &PinId) -> Option<String> {
        self.reference(pin).map(|r| format!("{r}.{}", pin.number))
    }

    /// The terminal a builder names `REF.PIN`. A name two terminals answer to (a reused sheet not
    /// yet annotated apart) is refused rather than guessed.
    pub fn terminal(&self, label: &str) -> Result<&PinId> {
        match self.by_label.get(label).map(Vec::as_slice) {
            Some([one]) => Ok(one),
            Some([]) | None => Err(format!("the sheet has no terminal {label}")),
            Some(_) => Err(format!(
                "{label} names more than one terminal of the sheet; annotate the sheet first"
            )),
        }
    }

    /// The groups of physical terminals, by instance path and pin. Sheet ports
    /// join the graph across file boundaries but have no leads to seat or compare.
    /// Retain them in the source graph for tracing. Dangling pins stay separate.
    pub fn intended(&self) -> Vec<BTreeSet<PinId>> {
        let mut groups: Vec<BTreeSet<_>> = self.graph.groups.iter()
            .map(|g| g.iter().filter(|pin| self.reference(pin).is_some()).cloned().collect())
            .filter(|group: &BTreeSet<_>| !group.is_empty())
            .collect();
        groups.sort();
        groups
    }

    /// Resolve the actual graph's `REF.PIN` groups to sheet terminals. A lead the sheet does not
    /// have is listed in [`Realized::unknown`] with the reason, never silently dropped.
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

/// Every terminal whose group differs between `intended` and `actual`, by identity alone.
///
/// For each terminal of either partition the other members of its group are compared: what the
/// actual graph adds is `joined`, what it lacks is `left`. A terminal of the intended graph that
/// the actual one seats nowhere is `seated: false`. Group order and names play no part.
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

/// The sheet projected as the one in-memory [`Document`] the board, prototype and wiring readers
/// take: read-only, rebuilt from the KiCad sources whenever they change, never edited and never
/// saved. It is a second view of the circuit, not a second description of it.
#[derive(Debug)]
pub struct Projection {
    /// The projected design. Its nets are the sheet's groups and nothing else.
    pub document: Document,
    /// Sheet terminal to projected pin: every symbol pin of a terminal.
    pub pins: BTreeMap<PinId, Pin>,
    /// Projected pin to the sheet terminal of its first symbol pin.
    pub terminals: BTreeMap<Pin, PinId>,
    /// Each instance of the document as the sheet view names it: its sheet instance path, its
    /// reference and the symbol of each unit, the `sheet_path` and `symbol` a
    /// `SheetPin` selection carries.
    pub occurrences: BTreeMap<Id, SheetOccurrence>,
}

/// One instance of a [`Projection`], by the identity the sheet gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetOccurrence {
    /// The sheet instance path, `/` for the root sheet.
    pub sheet_path: String,
    /// The reference its sheet instance gives it.
    pub reference: String,
    /// The UUID of each of its symbols, one per unit.
    pub symbols: BTreeSet<String>,
}

impl Projection {
    /// The instance a sheet selection names: a symbol of one of its units at `sheet_path`.
    pub fn instance(&self, sheet_path: &str, symbol: &str) -> Option<Id> {
        self.occurrences
            .iter()
            .find(|(_, o)| o.sheet_path == sheet_path && o.symbols.contains(symbol))
            .map(|(&id, _)| id)
    }

    /// The instance a bench contact row names by reference (`R1`), when exactly one sheet
    /// instance carries that reference; `None` when none does or several do.
    pub fn instance_named(&self, reference: &str) -> Option<Id> {
        let mut found = self
            .occurrences
            .iter()
            .filter(|(_, o)| o.reference == reference)
            .map(|(&id, _)| id);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// The projected pin a bench contact row names (`R1`, `2`): the terminal its symbol pin
    /// `number` lands on, through any unit and any stacked pin.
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

    /// The document's nets as the sheet terminals they join: for each net, every sheet pin that
    /// lands on one of its pins, ordered as [`SheetGraph::groups`] orders its groups. On a sheet
    /// whose every group holds a part's pin, this is the sheet's own grouping.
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

/// One part of the sheet as a board places it ([`ProjectSheet::parts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPart {
    /// The reference its sheet instance gives it.
    pub reference: String,
    /// The symbol, `Nickname:Name`.
    pub symbol: String,
    /// The footprint its symbol names, `Nickname:Name`.
    pub footprint: String,
    /// The KiCad instance path a board placement carries as `(path ...)`: the sheet path and the
    /// symbol's UUID.
    pub path: String,
    /// Its sheet terminals by pin number.
    pub pins: BTreeMap<String, PinId>,
}

/// One occurrence of the projection: a reference at one sheet instance path, every unit of it.
struct Occurrence {
    reference: String,
    lib_id: String,
    footprint: String,
    schematic_at: crate::Point,
    rotation_mdeg: i32,
    properties: BTreeMap<String, String>,
    /// Sheet terminals of this occurrence, by pin number.
    pins: BTreeMap<String, PinId>,
}

impl ProjectSheet {
    /// Every occurrence, by sheet instance path and reference: the units of one part are one.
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
            // No footprint is a leaded part tested on a breadboard: `local_part` reads its leads,
            // or refuses it by name when its symbol measures none, and no board takes it.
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
            // Value and model selections belong to the occurrence, not
            // its shared part. Resolve a reused sheet's actual reference.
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

    /// The parts a board places for this sheet: one per occurrence, every unit of it together,
    /// with the footprint its symbol names and the KiCad instance path a board placement answers
    /// to. A leaded part with no footprint is listed with an empty one, which every board
    /// reader refuses by name: only a breadboard takes it.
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
    /// Project the sheet as a [`Document`] named `id`, each part read by [`local_part`] from the
    /// project's own library: the symbol's pins and the pads of the footprint its `Footprint`
    /// property names, a pin joined to the pad of its number as KiCad joins them; a leaded part
    /// with no footprint by the leads its symbol measures. A symbol with neither footprint nor
    /// leads, a library the tables do not name, or an open pin or pad is refused by name and
    /// line, never projected partly.
    ///
    /// The board pose is the sheet position until a board is bound: this projection states the
    /// circuit, not a layout. A sub-sheet port is a terminal of the sheet graph but of no part, so
    /// it stays out of the parts and is kept by the nets it joins.
    pub fn project(&self, files: &BTreeMap<String, Vec<u8>>, id: Id) -> Result<Projection> {
        let occurrences = self.occurrences()?;

        // One part per symbol and footprint, read from the project's own library alone.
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

        // Occurrences become instances of module 1; terminals map by pin number.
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
            // Every symbol pin of a terminal answers to it: a split function's pins in each unit
            // and the pins stacked under its visible one. The first is the one it is named by.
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
                    // An exported board net keeps the global or root label when the
                    // matching port also has a qualified child-local alias.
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