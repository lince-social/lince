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

use crate::kicad::component::{PIN_TYPES, role_of};
use crate::kicad::library_table::LibraryTable;
use crate::kicad::sheet::{PinId, SheetFile, SheetGraph, flatten};
use crate::kicad::symbol::SymbolLibrary;
use crate::library::{self, Manifest, Mapping};
use crate::{Board, Design, Document, Id, Instance, MAX_COORD, Module, Net, Part, Pin, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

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
        let symbol = self
            .files
            .values()
            .flat_map(|f| f.symbols().iter().map(move |s| (f, s)))
            .find(|(_, s)| s.uuid == pin.symbol)?;
        let root_uuid = self.files.get(&self.root).map(SheetFile::uuid).unwrap_or("");
        let tail = if pin.path == "/" { "" } else { pin.path.as_str() };
        let full = format!("/{root_uuid}{tail}");
        let annotated = symbol
            .1
            .instances
            .iter()
            .find(|i| i.path == full || (pin.path == "/" && i.path == "/"))
            .map(|i| i.reference.clone());
        Some(annotated.unwrap_or_else(|| symbol.1.reference.clone()))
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

    /// The intended groups, by terminal identity. A terminal on no wire is in none of them and
    /// is listed in [`SheetGraph::dangling`].
    pub fn intended(&self) -> Vec<BTreeSet<PinId>> {
        self.graph.groups.clone()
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
    /// Sheet terminal to projected pin.
    pub pins: BTreeMap<PinId, Pin>,
    /// Projected pin to sheet terminal.
    pub terminals: BTreeMap<Pin, PinId>,
}

/// One occurrence of the projection: a reference at one sheet instance path, every unit of it.
struct Occurrence {
    reference: String,
    lib_id: String,
    footprint: String,
    schematic_at: crate::Point,
    /// Sheet terminals of this occurrence, by pin number.
    pins: BTreeMap<String, PinId>,
}

impl ProjectSheet {
    /// Project the sheet as a [`Document`] named `id`, reading each symbol's pins from the
    /// project's own symbol library and its pads from the footprint its `Footprint` property
    /// names, both through the project's library tables. A pin maps to the pad of its number, as
    /// KiCad joins them; a symbol with no footprint, a library the tables do not name or a pin
    /// with no pad is refused by name, never projected partly.
    ///
    /// The board pose is the sheet position until a board is bound: this projection states the
    /// circuit, not a layout. A sub-sheet port is a terminal of the sheet graph but of no part, so
    /// it stays out of the parts and is kept by the nets it joins.
    pub fn project(&self, files: &BTreeMap<String, Vec<u8>>, id: Id) -> Result<Projection> {
        let table = |file: &str| -> Result<Option<LibraryTable>> {
            files.get(file).map(|b| LibraryTable::parse(file, b)).transpose()
        };
        let symbol_table = table("sym-lib-table")?;
        let footprint_table = table("fp-lib-table")?;
        let library_path = |table: &Option<LibraryTable>,
                            what: &str,
                            lib_id: &str|
         -> Result<(String, String)> {
            let (nickname, name) = lib_id
                .split_once(':')
                .ok_or_else(|| format!("{what} {lib_id:?} names no library"))?;
            let table = table
                .as_ref()
                .ok_or_else(|| format!("the project has no {what} library table"))?;
            let entry = table.entry(nickname).ok_or_else(|| {
                format!("{what} library {nickname:?} is not in the project's table")
            })?;
            let path = table.resolve(entry, Path::new(""))?;
            Ok((path.to_string_lossy().into_owned(), name.to_string()))
        };
        fn text<'a>(files: &'a BTreeMap<String, Vec<u8>>, name: &str) -> Result<&'a str> {
            let bytes = files
                .get(name)
                .ok_or_else(|| format!("the project has no {name}"))?;
            std::str::from_utf8(bytes).map_err(|e| format!("{name}: not UTF-8 ({e})"))
        }

        // Every occurrence, by sheet instance path and reference: the units of one part are one.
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
            let symbol = self
                .files
                .values()
                .flat_map(|f| f.symbols())
                .find(|s| s.uuid == pin.symbol)
                .ok_or_else(|| format!("{reference}: its symbol is not in the sheet"))?;
            let footprint = symbol.footprint.clone().filter(|f| !f.is_empty()).ok_or_else(|| {
                format!("{reference} has no footprint, so it cannot be projected")
            })?;
            let occurrence = occurrences
                .entry((pin.path.clone(), reference.clone()))
                .or_insert_with(|| Occurrence {
                    reference: reference.clone(),
                    lib_id: symbol.lib_id.clone(),
                    footprint: footprint.clone(),
                    schematic_at: symbol.at,
                    pins: BTreeMap::new(),
                });
            if occurrence.lib_id != symbol.lib_id || occurrence.footprint != footprint {
                return Err(format!(
                    "{reference}: its units name different symbols or footprints"
                ));
            }
            occurrence.pins.insert(pin.number.clone(), pin.clone());
        }

        // One part per symbol and footprint, imported by the bounded importer.
        let mut parts: BTreeMap<(String, String), (Id, Part)> = BTreeMap::new();
        for o in occurrences.values() {
            let key = (o.lib_id.clone(), o.footprint.clone());
            if parts.contains_key(&key) {
                continue;
            }
            let (symbol_file, symbol_name) = library_path(&symbol_table, "symbol", &o.lib_id)?;
            let (footprint_dir, footprint_name) =
                library_path(&footprint_table, "footprint", &o.footprint)?;
            let footprint_file = format!("{footprint_dir}/{footprint_name}.kicad_mod");
            let symbol_text = text(files, &symbol_file)?;
            let library = SymbolLibrary::parse(&symbol_file, symbol_text.as_bytes())?;
            let symbol = library
                .symbols()
                .iter()
                .find(|s| s.name == symbol_name)
                .ok_or_else(|| format!("{symbol_file} has no symbol {symbol_name}"))?;
            let mut mappings = Vec::new();
            let mut seen = BTreeSet::new();
            for p in &symbol.pins {
                if !seen.insert(p.number.clone()) {
                    continue;
                }
                if !PIN_TYPES.iter().any(|(e, _)| *e == p.electrical) {
                    return Err(format!(
                        "{} pin {}: its pin type takes no importer role",
                        o.lib_id, p.number
                    ));
                }
                mappings.push(Mapping::one_to_one(
                    mappings.len() as Id + 1,
                    &p.number,
                    &p.number,
                    role_of(p.electrical),
                    true,
                    None,
                ));
            }
            let manifest = Manifest {
                library: o.lib_id.clone(),
                revision: "sheet".into(),
                symbol: symbol_name.clone(),
                footprint: footprint_name.clone(),
                license: "project".into(),
                mappings,
            };
            let part = library::import(&manifest, symbol_text, text(files, &footprint_file)?)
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
        for (n, o) in occurrences.values().enumerate() {
            let (part_id, part) = &parts[&(o.lib_id.clone(), o.footprint.clone())];
            design.parts.insert(*part_id, part.clone());
            let instance = n as Id + 1;
            let placed = Instance::placed(
                *part_id,
                1,
                o.reference.clone(),
                o.schematic_at,
                o.schematic_at,
            );
            design.instances.insert(instance, placed);
            for (&terminal, t) in &part.terminals {
                if let Some(sheet_pin) = o.pins.get(&t.pin) {
                    pins.insert(sheet_pin.clone(), Pin { instance, terminal });
                }
            }
        }
        for (index, group) in self.graph.groups.iter().enumerate() {
            let members: BTreeSet<Pin> = group.iter().filter_map(|p| pins.get(p).copied()).collect();
            if members.is_empty() {
                continue;
            }
            let name = self
                .graph
                .net_names
                .get(&index)
                .and_then(|n| n.iter().next().cloned())
                .unwrap_or_else(|| format!("Net-{}", index + 1));
            design.nets.insert(
                index as Id + 1,
                Net {
                    name,
                    pins: members,
                },
            );
        }
        let terminals = pins.iter().map(|(s, p)| (*p, s.clone())).collect();
        Ok(Projection {
            document: Document::new(id, design)?,
            pins,
            terminals,
        })
    }
}