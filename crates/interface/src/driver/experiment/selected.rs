//! **New experiment** on a selected terminal of the project's own sheet (Ailuros 13, "After 10,
//! select **New experiment** on J1.2, choose RET as reference and add a virtual source and meter.
//! Run the native solver, vary probe loading and compare traces in Lince. Use physical parasitics
//! only when selected from 12. Offer a separate reference run with its own availability and
//! result.").
//!
//! Everything here reads the **session's** sheet: the `.kicad_sch` the builder drew or opened,
//! staged in the project, never a fixture. Every terminal is held by its stable identity — sheet
//! path, symbol UUID and pin number ([`Terminal`]) — and shown as the builder reads it, `J1.2
//! (SENSE)`. A node number is an artefact of [`Checked::of`] and is never saved.
//!
//! | Thing | Where it lives | Role |
//! | --- | --- | --- |
//! | [`Setup`], the recipe | `experiments/<id>.json` | source |
//! | The recipe and sheets read for each run | `experiments/inputs/<digest>.ref` | reference copies, shared by digest |
//! | [`Trace`]s, one per native run | `experiments/<id>.traces.json` | derived from those exact copies |
//! | The reference deck | `experiments/<id>.reference.cir` | derived from the recipe and the sheet |
//! | The `spice-passive/1` feed of `lince-mixed-signal` | `experiments/<id>.passive.cir` | derived from the recipe and the sheet |
//! | The reference comparison, with the solver's version ([`receive`]) | `experiments/<id>.reference.json` | derived from the recipe, the sheet and the deck |
//!
//! The circuit itself is [`checked`](super::checked)'s: one compilation of the sheet, a map
//! between terminals and nodes both ways, the design check on exactly what is solved, and the
//! same parts fed to `lince-mixed-signal`. Each run is a `lince-network-instruments`
//! [`Experiment`] on that circuit, its probes the meter and the source current.
//!
//! Four rules, each enforced in the code below rather than assumed:
//!
//! - **Instruments belong to the experiment.** The virtual source and the meter are added to the
//!   compiled circuit by [`Setup::instrumented`]; the sheet is never edited. A loaded meter is one
//!   resistor between its tips, present once.
//! - **Ideal wires unless 12 is selected.** [`Setup::parasitics`] is `None` until a builder
//!   selects a traced supply and return path from 12 ([`Parasitics::from_path`]); only then do its
//!   segments enter the circuit, in series with the source's two leads, one element per segment.
//! - **A trace keeps its inputs.** Each [`Trace`] records the sheet digest and the recipe's
//!   question it answered, so [`compare`] marks a trace stale for a changed input and keeps it
//!   readable, never deleting it and never presenting it as current. A run is solved apart and
//!   kept only by [`land_native`]: one cancelled ([`NativeRuns`]), or one whose recipe or sheet
//!   changed while it ran, adds nothing.
//! - **The reference run is separate.** [`offer_reference`] has its own availability
//!   ([`reference_availability`]) and its own result ([`ReferenceResult`]); an unavailable worker
//!   is an **unverified** comparison, never a disagreement, and it leaves every native trace as it
//!   was. The run itself is [`worker`](super::worker)'s: its reply comes back to [`receive`].

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use lince_ailuros_package::Role;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Jobs, Landed, Outcome, Reply, Running};
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::power::{PathGraph, saved};
use lince_ailuros_project::session::{Edit, Session, Started, sha256_hex};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::sheet::PinId;
use lince_network_instruments::experiment::{Experiment, Results, Revision};
use lince_network_instruments::probe::Probe;
use lince_network_solver::{Element, ElementId, Model, Node};
use lince_worker::tool::ngspice::{self, Command};
use serde::{Deserialize, Serialize};

use super::checked::{self, Checked, Fed, Map};
use super::circuit::{Declared, Device, declared};
use super::compiled::Compiled;
use super::equivalent::Comparison;
use super::hierarchy::Hierarchy;
use crate::driver::ailuros_project::Shared;

/// The schema of a saved recipe.
pub const SCHEMA: &str = "ailuros.terminal-experiment/1";
/// The producer named on every derived member this module writes.
pub const PRODUCER: &str = "lince-interface terminal experiment";
/// The solver authority of a circuit compiled here.
pub const AUTHORITY: u64 = 131;
/// How far the reference may be from the native reading, volts (Ailuros 13: 1 mV).
pub const VOLT_TOLERANCE: f64 = 1e-3;
/// How far the reference may be from the native source current, amperes (Ailuros 13: 1 µA).
pub const AMP_TOLERANCE: f64 = 1e-6;
/// The sample period and stop time of an operating-point experiment, nanoseconds. Storage is
/// refused, so every sample is the operating point; the last one is read.
pub const DC_NS: u64 = 1_000;

/// The recipe's package path.
pub fn recipe_path(id: &str) -> String {
    format!("experiments/{id}.json")
}

/// The package path of the native traces.
pub fn traces_path(id: &str) -> String {
    format!("experiments/{id}.traces.json")
}

/// The package path of the generated reference deck.
pub fn deck_path(id: &str) -> String {
    format!("experiments/{id}.reference.cir")
}

/// The package path of the generated `spice-passive/1` subcircuit `lince-mixed-signal` is fed.
pub fn passive_path(id: &str) -> String {
    format!("experiments/{id}.passive.cir")
}

/// A terminal by its stable identity: the sheet instance path, the symbol UUID and the pin number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    /// Sheet instance path. `/` is the root sheet.
    pub path: String,
    /// The symbol's UUID.
    pub symbol: String,
    /// The pin number as the symbol declares it.
    pub pin: String,
}

impl Terminal {
    fn of(pin: &PinId) -> Terminal {
        Terminal {
            path: pin.path.clone(),
            symbol: pin.symbol.clone(),
            pin: pin.number.clone(),
        }
    }

    pub(super) fn pin_id(&self) -> PinId {
        PinId {
            path: self.path.clone(),
            symbol: self.symbol.clone(),
            number: self.pin.clone(),
        }
    }
}

/// The project's sheet design, read and partitioned once: the root sheet beside the project file
/// and every sub-sheet it places, flattened into one partition ([`Hierarchy`]).
pub struct Sheet {
    /// The root sheet's package path.
    pub path: String,
    /// The design's digest: SHA-256 of the root sheet's exact bytes (the digest the session
    /// stages it under) when that sheet is the whole design, otherwise of every sheet and project
    /// variable the design is read from ([`Hierarchy::digest`]).
    pub digest: String,
    pub(super) hierarchy: Hierarchy,
    /// The behavior models a placed part may link (`Ailuros Model` = `<file>#<revision>`): every
    /// `experiments/*.json` member of the project, by path. A published revision is never
    /// rewritten in place, so the link the sheet states pins these bytes and the design digest
    /// need not carry them.
    pub(super) models: BTreeMap<String, Vec<u8>>,
    pub(super) profile: Option<super::inputs::Profile>,
}

impl Sheet {
    /// Resolve the entry sheet again after project changes. A former
    /// single-sheet fallback may no longer be the design being edited.
    pub(crate) fn root_path(session: &Session) -> Result<String, String> {
        let sheets: Vec<&String> = session
            .sources()
            .keys()
            .filter(|path| path.ends_with(".kicad_sch"))
            .collect();
        let entry = session.entry();
        let beside = entry
            .strip_suffix(".kicad_pro")
            .map(|stem| format!("{stem}.kicad_sch"));
        let path = match (beside, sheets.as_slice()) {
            (Some(root), _) if sheets.iter().any(|p| **p == root) => root,
            (_, [one]) => (*one).clone(),
            (_, []) => {
                return Err(
                    "this project has no sheet yet; draw the circuit (10) before starting an \
                     experiment on one of its terminals"
                        .to_owned(),
                );
            }
            (_, many) => {
                return Err(format!(
                    "this project carries {} sheets and none sits beside {entry}; the root sheet \
                     is ambiguous",
                    many.len()
                ));
            }
        };
        Ok(path)
    }

    /// The project's sheet design: the root, every sub-sheet it places
    /// and the project's text variables.
    pub fn of(session: &Session) -> Result<Sheet, String> {
        let path = Self::root_path(session)?;
        let entry = session.entry();
        let project = session
            .bytes_of(entry)
            .filter(|_| entry.ends_with(".kicad_pro"))
            .map(|bytes| (entry, bytes));
        let hierarchy = Hierarchy::read(&path, |member| session.bytes_of(member), project)?;
        let models = session
            .sources()
            .iter()
            .filter(|(path, _)| path.starts_with("experiments/") && path.ends_with(".json"))
            .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
            .collect();
        Ok(Sheet {
            models,
            ..Sheet::whole(hierarchy)
        })
    }

    /// One sheet from its bytes, with no sub-sheet and no project variables.
    #[cfg(test)]
    pub fn parse(path: &str, bytes: &[u8]) -> Result<Sheet, String> {
        let hierarchy = Hierarchy::read(path, |member| (member == path).then_some(bytes), None)?;
        Ok(Sheet::whole(hierarchy))
    }

    fn whole(hierarchy: Hierarchy) -> Sheet {
        Sheet {
            path: hierarchy.root_path(),
            digest: hierarchy.digest().to_owned(),
            hierarchy,
            models: BTreeMap::new(),
            profile: None,
        }
    }

    /// This design with `models` as the project's behavior model files, for a sheet read from
    /// its bytes alone.
    #[cfg(test)]
    pub fn with_models(self, models: BTreeMap<String, Vec<u8>>) -> Sheet {
        Sheet { models, ..self }
    }

    /// Every member the design is read from, the root sheet first.
    pub fn members(&self) -> Vec<String> {
        self.hierarchy.members()
    }

    /// Whether `terminal` is a pin of a symbol placed in this design.
    pub fn has(&self, terminal: &Terminal) -> bool {
        self.hierarchy
            .occurrence(&terminal.path, &terminal.symbol)
            .is_some_and(|o| o.pins.contains(&terminal.pin))
    }

    /// `J1.2`: the designator and pin alone.
    pub fn short(&self, terminal: &Terminal) -> String {
        let reference = self
            .hierarchy
            .occurrence(&terminal.path, &terminal.symbol)
            .map_or(terminal.symbol.as_str(), |o| o.reference.as_str());
        format!("{reference}.{}", terminal.pin)
    }

    /// `J1.2 (SENSE)`: the designator and pin, the sheet it is placed on when that is not the
    /// root (`R3.1 on Stage B`), and the net name when a label names it.
    pub fn display(&self, terminal: &Terminal) -> String {
        let mut shown = self.short(terminal);
        let place = self.hierarchy.place(&terminal.path);
        if !place.is_empty() {
            shown = format!("{shown} on {place}");
        }
        match self.hierarchy.graph.name_of(&terminal.pin_id()) {
            Some(net) => format!("{shown} ({net})"),
            None => shown,
        }
    }

    /// The terminal a shared selection names, when it is a pin of this design.
    ///
    /// The selection carries the sheet instance path and the symbol's UUID; a selection whose
    /// path the design lacks is read by the UUID's one occurrence, and one made by designator is
    /// read too, since the design resolves either to the same placed symbol.
    pub fn selected(&self, object: &ObjectRef) -> Option<Terminal> {
        let ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin,
        } = &object.key
        else {
            return None;
        };
        let (path, uuid) = if self.hierarchy.occurrence(sheet_path, symbol).is_some() {
            (sheet_path.clone(), symbol.clone())
        } else {
            let mut found: Vec<(String, String)> = self
                .hierarchy
                .paths_of(symbol)
                .into_iter()
                .map(|path| (path, symbol.clone()))
                .collect();
            if found.is_empty() {
                found = self.hierarchy.by_reference(symbol);
            }
            match found.as_slice() {
                [one] => one.clone(),
                _ => return None,
            }
        };
        let terminal = Terminal {
            path,
            symbol: uuid,
            pin: pin.clone(),
        };
        self.has(&terminal).then_some(terminal)
    }

    /// A terminal a builder typed: `J1.2` by designator and pin, or a net name such as `RET`.
    ///
    /// Named nets take precedence over pin names. Prefer a connector so the port is saved by
    /// identity and survives renaming the label.
    pub fn resolve(&self, text: &str) -> Result<Terminal, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("type a terminal such as J1.2 or a net name such as RET".to_owned());
        }
        if let Some((reference, pin)) = text.rsplit_once('.') {
            let found = self.hierarchy.by_reference(reference);
            match found.as_slice() {
                [] => (),
                [(path, symbol)] => {
                    let terminal = Terminal {
                        path: path.clone(),
                        symbol: symbol.clone(),
                        pin: pin.to_owned(),
                    };
                    return if self.has(&terminal) {
                        Ok(terminal)
                    } else {
                        Err(format!("{reference} has no pin {pin} on {}", self.path))
                    };
                }
                many => {
                    return Err(format!(
                        "{reference} names {} parts of the design ({}); annotate it so each part \
                         has its own designator",
                        many.len(),
                        many.iter()
                            .map(|(path, symbol)| self.hierarchy.part(path, symbol))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        }
        let graph = &self.hierarchy.graph;
        let named: Vec<usize> = (0..graph.groups.len())
            .filter(|group| {
                graph.names.get(group).is_some_and(|name| name == text)
                    || graph
                        .net_names
                        .get(group)
                        .is_some_and(|names| names.contains(text))
            })
            .collect();
        match named.as_slice() {
            [group] => self.representative(*group).ok_or_else(|| {
                format!("the net {text} on {} joins no placed terminal", self.path)
            }),
            [] => self.named_pin(text),
            _ => Err(format!(
                "{} separate groups are named {text}; choose one of their terminals instead",
                named.len()
            )),
        }
    }

    /// A bench-originated sheet may have only wire segments and no net labels. A
    /// device's VIN is an input, the connector's VIN is the port. Resolve here on
    /// the drawn sheet so that moving a jumper cannot silently move the supply.
    fn named_pin(&self, name: &str) -> Result<Terminal, String> {
        let mut named = Vec::new();
        for ((path, symbol), occurrence) in self.hierarchy.occurrences() {
            let Some(definition) = self.hierarchy.library(path, symbol) else {
                continue;
            };
            for pin in definition
                .pins
                .iter()
                .filter(|p| name != "~" && p.name == name && occurrence.pins.contains(&p.number))
            {
                named.push(Terminal {
                    path: path.clone(),
                    symbol: symbol.clone(),
                    pin: pin.number.clone(),
                });
            }
        }
        self.choose_pin(name, named)
    }

    fn choose_pin(&self, name: &str, mut named: Vec<Terminal>) -> Result<Terminal, String> {
        named.sort();
        named.dedup();
        let mut ports = named.iter().filter(|t| self.connector(&t.path, &t.symbol));
        match (ports.next(), ports.next(), named.as_slice()) {
            (Some(port), None, _) | (_, _, [port]) => Ok(port.clone()),
            (_, _, []) => Err(format!(
                "{name} is neither a terminal such as J1.2 nor a net or pin named on {}",
                self.path
            )),
            _ => Err(format!(
                "{} pins are named {name} ({}); name one net {name} on the sheet instead",
                named.len(),
                named.iter().map(|t| self.short(t)).collect::<Vec<_>>().join(", ")
            )),
        }
    }

    fn connector(&self, path: &str, symbol: &str) -> bool {
        self.hierarchy.symbol(path, symbol).is_some_and(|s| {
            declared(&s.lib_id, Some(s.value.as_str())) == Declared::Terminals
        })
    }

    /// One terminal of a connected group: a connector's pin when the group has one, otherwise the
    /// smallest identity. A sub-sheet's port is no placed terminal and is never chosen.
    fn representative(&self, group: usize) -> Option<Terminal> {
        let members = self.hierarchy.graph.groups.get(group)?;
        let placed = |pin: &&PinId| self.hierarchy.occurrence(&pin.path, &pin.symbol).is_some();
        let connector = members.iter().filter(placed)
            .find(|pin| self.connector(&pin.path, &pin.symbol));
        connector
            .or_else(|| members.iter().find(placed))
            .map(Terminal::of)
    }
}

/// The experiment's virtual source: an ideal voltage from `plus` to the chosen reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpec {
    /// The terminal its positive lead is on.
    pub plus: Terminal,
    /// Its output, volts.
    pub volts: f64,
}

/// The experiment's meter: on the observed terminal, against the reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterSpec {
    /// Its input resistance, ohms; `None` is an ideal observation.
    pub load_ohms: Option<f64>,
}

/// One modelled segment of a path selected from 12.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lead {
    /// Where it is, as [`ObjectRef::to_text`] writes it.
    pub at: String,
    /// Its resistance, ohms.
    pub ohms: f64,
    /// Measured, routed or estimated, as 12 states it.
    pub basis: String,
    /// The revision its ohms were taken at.
    pub revision: String,
}

/// The physical parasitics of a supply and return path traced in 12, selected for this
/// experiment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parasitics {
    /// The path's name, as the builder selected it.
    pub path: String,
    /// The traced member and its upstream inputs at selection, even if a later
    /// extraction happens to give the same resistance.
    pub basis: String,
    /// The supply side, in order from the source.
    pub supply: Vec<Lead>,
    /// The return side, in order back to the source.
    pub returns: Vec<Lead>,
}

impl Parasitics {
    /// The segments of a path 12 traced, each kept as its own element.
    ///
    /// A path with no return is refused here, as 12 refuses it: a supply that never comes back is
    /// not a circuit.
    pub fn from_path(name: &str, path: &PathGraph) -> Result<Parasitics, String> {
        if path.returns.is_empty() {
            return Err(format!(
                "{name} has no return; select a path whose return 12 has traced"
            ));
        }
        let lead = |at: &ObjectRef| -> Result<Lead, String> {
            let segment = path
                .segments
                .get(at)
                .ok_or_else(|| format!("{name} lists a segment it does not model"))?;
            Ok(Lead {
                at: at.to_text(),
                ohms: segment.ohms,
                basis: segment.source.label().to_owned(),
                revision: segment.revision.0.clone(),
            })
        };
        Ok(Parasitics {
            path: name.to_owned(),
            basis: String::new(),
            supply: path.supply.iter().map(&lead).collect::<Result<_, _>>()?,
            returns: path.returns.iter().map(&lead).collect::<Result<_, _>>()?,
        })
    }

    fn kept(session: &Session, path: &str, graph: &PathGraph) -> Result<Self, String> {
        let staged = session.require_current(path)?;
        let mut selected = Self::from_path(path, graph)?;
        selected.basis = session.derived_versions().remove(path)
            .unwrap_or_else(|| staged.digest.clone());
        Ok(selected)
    }

    fn line(&self) -> String {
        let sum = |leads: &[Lead]| leads.iter().map(|l| l.ohms).sum::<f64>();
        format!(
            "{} · {} supply segment(s), {} Ω · {} return segment(s), {} Ω",
            self.path,
            self.supply.len(),
            sum(&self.supply),
            self.returns.len(),
            sum(&self.returns)
        )
    }
}

/// A kept path's short name: the traced load, `R2` for `bench/paths/R2.trace.json`.
fn path_name(path: &str) -> &str {
    path.strip_prefix(saved::DIRECTORY)
        .and_then(|p| p.strip_suffix(saved::SUFFIX))
        .unwrap_or(path)
}

/// The traced paths the project keeps from 12, by short name, for the builder to choose from.
pub fn traced_names(session: &Session) -> Vec<String> {
    session
        .traced_paths()
        .iter()
        .map(|(path, _)| path_name(path).to_owned())
        .collect()
}

/// **Include parasitics**: the supply and return path 12 traced and the project keeps, chosen by
/// its load (`R2`) or its package path, as this experiment's parasitics. Empty picks the only
/// one kept. Refused: nothing kept yet, a name 12 does not keep, an empty name among several, a
/// path with no return.
pub fn select_parasitics(session: &Session, typed: &str) -> Result<Parasitics, String> {
    let kept = session.traced_paths();
    let typed = typed.trim();
    let names = || {
        kept.iter()
            .map(|(path, _)| path_name(path))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if kept.is_empty() {
        return Err(
            "12 keeps no traced path yet: Trace supply and return on a load, and its closed round \
             trip is kept for an experiment to select"
                .to_owned(),
        );
    }
    let (path, graph) = if typed.is_empty() {
        match kept.as_slice() {
            [one] => one,
            _ => {
                return Err(format!(
                    "12 keeps {} traced paths; type the one to include: {}",
                    kept.len(),
                    names()
                ));
            }
        }
    } else {
        kept.iter()
            .find(|(path, _)| path == typed || path_name(path) == typed)
            .ok_or_else(|| format!("12 keeps no traced path {typed}; it keeps {}", names()))?
    };
    Parasitics::kept(session, path, graph)
}

/// What the recipe's parasitics are, said against what 12 keeps now: ideal wires, the selected
/// path, or the selected path with a note that 12 retraced it or no longer keeps it, so the
/// builder includes it again rather than reading an old path as current.
pub fn parasitics_status(session: &Session, setup: &Setup) -> String {
    let Some(selected) = &setup.parasitics else {
        let names = traced_names(session);
        return if names.is_empty() {
            "none selected · ideal wires; 12 keeps no traced path yet".to_owned()
        } else {
            format!(
                "none selected · ideal wires; 12 keeps {} · Include parasitics enters one in the \
                 circuit",
                names.join(", ")
            )
        };
    };
    let now = session
        .traced_paths()
        .into_iter()
        .find(|(path, _)| *path == selected.path)
        .map(|(path, graph)| Parasitics::kept(session, &path, &graph));
    match now {
        Some(Ok(now)) if now == *selected => format!("selected from 12 · {}", selected.line()),
        Some(_) => format!(
            "selected from 12 · {} · 12 has traced it again since; Include parasitics again to \
             use the new path",
            selected.line()
        ),
        None => format!(
            "selected from 12 · {} · 12 no longer keeps this path",
            selected.line()
        ),
    }
}

/// The editable recipe: what to ask again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// The recipe's stable id.
    pub id: String,
    /// The package path of the sheet it reads.
    pub sheet: String,
    /// The terminal the experiment was started on, which the meter observes.
    pub observed: Terminal,
    /// The simulation reference, node 0.
    pub reference: Option<Terminal>,
    /// The virtual source.
    pub source: Option<SourceSpec>,
    /// The meter.
    pub meter: Option<MeterSpec>,
    /// Physical parasitics selected from 12. `None` is ideal wires.
    pub parasitics: Option<Parasitics>,
}

/// The experiment's circuit with its instruments attached, built for both solvers.
pub struct Instrumented {
    /// What `lince-network-solver` is fed: the parts connected to the reference, the selected
    /// path's segments and the virtual source. A loaded meter's resistor is not here: it belongs
    /// to the meter's probe, which adds it once when attached.
    pub circuit: Revision,
    /// The `lince-network-instruments` experiment on it: probe 0 the meter, probe 1 the source
    /// current, one operating point.
    pub experiment: Experiment,
    /// Terminals and nodes, both ways.
    pub map: Map,
    /// The parts left out because nothing connects them to the reference.
    pub left_out: Vec<String>,
    /// The observed node.
    pub observed: Node,
    /// The virtual source's element.
    pub source: ElementId,
    /// The elements the experiment added, by name.
    pub added: BTreeMap<ElementId, String>,
    /// The design check's warnings, at terminals. Its errors refuse the run.
    pub warnings: Vec<String>,
    /// What `lince-mixed-signal` was fed from the same parts.
    pub fed: Fed,
}

impl Instrumented {
    /// Every element solved: the circuit and the meter's load, present once.
    pub fn solved(&self) -> Vec<Element> {
        let mut all = self.circuit.elements.clone();
        all.extend(self.experiment.probes.iter().filter_map(Probe::loading_element));
        all
    }
}

impl Setup {
    /// A fresh recipe started on `observed`, with nothing attached yet.
    pub fn new(id: &str, sheet: &Sheet, observed: Terminal) -> Setup {
        Setup {
            schema: SCHEMA.to_owned(),
            id: id.to_owned(),
            sheet: sheet.path.clone(),
            observed,
            reference: None,
            source: None,
            meter: None,
            parasitics: None,
        }
    }

    /// The recipe's bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| format!("the recipe could not be written: {e}"))
    }

    /// A recipe read back. Another schema is refused, never guessed at.
    pub fn read(bytes: &[u8]) -> Result<Setup, String> {
        let setup: Setup = serde_json::from_slice(bytes)
            .map_err(|e| format!("the recipe could not be read: {e}"))?;
        if setup.schema != SCHEMA {
            return Err(format!(
                "the recipe is {}, not {SCHEMA}",
                setup.schema
            ));
        }
        Ok(setup)
    }

    /// The question a trace answers, apart from the meter's loading: which sheet, which terminal,
    /// against which reference, driven by which source over which path. Varying the probe loading
    /// asks the same question; changing any of these asks another.
    pub fn conditions(&self) -> String {
        let question = (
            &self.sheet,
            &self.observed,
            &self.reference,
            &self.source,
            &self.parasitics,
        );
        sha256_hex(&serde_json::to_vec(&question).unwrap_or_default())
    }

    /// The checked sheet with the source, the parasitics a builder selected and the meter bound
    /// to it, as a `lince-network-instruments` experiment, and the same parts fed to
    /// `lince-mixed-signal`.
    pub fn instrumented(&self, sheet: &Sheet) -> Result<Instrumented, String> {
        if sheet.path != self.sheet {
            return Err(format!(
                "this experiment reads {} but the project's sheet is now {}",
                self.sheet, sheet.path
            ));
        }
        let reference = self.reference.as_ref().ok_or(
            "choose the reference first: type RET, or a terminal such as J1.3, and press Choose \
             reference",
        )?;
        let source = self
            .source
            .as_ref()
            .ok_or("add a virtual source: its terminal, such as VIN, and its volts")?;
        let meter = self
            .meter
            .as_ref()
            .ok_or("add a meter: leave its input resistance empty for an ideal observation")?;
        let mut c = Checked::of(sheet, reference)?;
        let storage: Vec<&str> = c
            .elements
            .iter()
            .filter(|e| matches!(e.model, Model::Capacitor { .. } | Model::Inductor { .. }))
            .filter_map(|e| c.map.part_of(e.id))
            .map(|p| p.reference.as_str())
            .collect();
        if !storage.is_empty() {
            return Err(format!(
                "{} store energy; this operating-point experiment solves resistive circuits and \
                 leaves stored energy to a transient study",
                storage.join(", ")
            ));
        }
        let observed = c.node(&self.observed).ok_or_else(|| {
            format!(
                "the observed terminal is not on {} any more; its meter is unbound",
                sheet.path
            )
        })?;
        if observed == 0 {
            return Err(format!(
                "{} is on the reference net itself; a meter across it measures nothing",
                sheet.display(&self.observed)
            ));
        }
        let plus = c.node(&source.plus).ok_or_else(|| {
            format!(
                "the source's terminal is not on {} any more; it is unbound",
                sheet.path
            )
        })?;
        if plus == 0 {
            return Err(format!(
                "{} is on the reference net, so the ideal source would be shorted by it",
                sheet.display(&source.plus)
            ));
        }
        if !source.volts.is_finite() {
            return Err("the virtual source needs a finite voltage".to_owned());
        }
        let mut added: BTreeMap<ElementId, String> = BTreeMap::new();

        // The source's two leads. With no path selected from 12 they are ideal wires: the source
        // sits directly on its terminal and the reference. A selected path puts each of its
        // segments in series, one element per segment, supply on the positive lead and return on
        // the negative, so the reference stays the terminal the builder chose.
        let (lead_plus, lead_minus) = match &self.parasitics {
            None => (plus, 0),
            Some(path) => {
                let mut segment =
                    |c: &mut Checked, lead: &Lead, side: &str, a: Node, b: Node| {
                        if lead.ohms.is_finite() && lead.ohms > 0. {
                            let id = c.push(a, b, Model::Resistor { ohms: lead.ohms });
                            added.insert(id, format!("{side} segment at {}", lead.at));
                            Ok(())
                        } else {
                            Err(format!(
                                "{} Ω at {} is not a usable segment resistance",
                                lead.ohms, lead.at
                            ))
                        }
                    };
                let mut at_plus = plus;
                for lead in path.supply.iter().rev() {
                    let node = c.fresh_node();
                    segment(&mut c, lead, "supply", node, at_plus)?;
                    at_plus = node;
                }
                let mut at_minus = 0;
                for lead in &path.returns {
                    let node = c.fresh_node();
                    segment(&mut c, lead, "return", at_minus, node)?;
                    at_minus = node;
                }
                (at_plus, at_minus)
            }
        };
        let source_id = c.push(
            lead_plus,
            lead_minus,
            Model::Voltage {
                volts: source.volts,
            },
        );
        added.insert(source_id, "virtual source".to_owned());
        let meter_probe = match meter.load_ohms {
            None => Probe::ideal("meter", observed, 0),
            Some(ohms) if ohms.is_finite() && ohms > 0. => {
                let id = c.next_id();
                added.insert(id, format!("meter input resistance {ohms} Ω"));
                Probe::meter("meter", observed, 0, ohms, id)
            }
            Some(ohms) => {
                return Err(format!("{ohms} Ω is not a meter input resistance"));
            }
        };

        // Solve the part of the circuit the reference reaches. A part nothing connects to it
        // carries no current; it is named rather than silently dropped.
        let mut reached: BTreeSet<Node> = BTreeSet::from([0]);
        loop {
            let before = reached.len();
            for e in &c.elements {
                if reached.contains(&e.a) || reached.contains(&e.b) {
                    reached.insert(e.a);
                    reached.insert(e.b);
                }
            }
            if reached.len() == before {
                break;
            }
        }
        // A part with no model that touches the solved circuit, or the observed terminal, blocks
        // the run at its own pins; one elsewhere on the sheet is only named.
        let touches = |at: &[Terminal]| {
            at.iter()
                .filter_map(|t| c.node(t))
                .any(|n| n == observed || reached.contains(&n))
        };
        let blocking: Vec<String> = c
            .unsupported
            .iter()
            .filter(|u| touches(u.at.as_slice()))
            .map(|u| u.line(sheet))
            .collect();
        if !blocking.is_empty() {
            return Err(blocking.join("; "));
        }
        if !reached.contains(&observed) {
            return Err(format!(
                "{} is not connected to the reference {}; nothing drives it",
                sheet.display(&self.observed),
                sheet.display(reference)
            ));
        }
        let (elements, left): (Vec<Element>, Vec<Element>) = c
            .elements
            .iter()
            .copied()
            .partition(|e| reached.contains(&e.a));
        let mut left_out: Vec<String> = left
            .iter()
            .filter_map(|e| c.map.part_of(e.id).map(|p| p.reference.clone()))
            .collect();
        left_out.extend(
            c.unsupported
                .iter()
                .filter(|u| !touches(u.at.as_slice()))
                .map(|u| format!("{} (no model)", u.part)),
        );

        // The design check on exactly what is solved, the meter's load included.
        let mut solved = elements.clone();
        solved.extend(meter_probe.loading_element());
        let findings = checked::check(sheet, &c.map, &solved, &added);
        if !findings.refusals.is_empty() {
            return Err(findings.refusals.join("; "));
        }

        // The same parts, and only the parts, to lince-mixed-signal.
        let parts: Vec<Element> = elements
            .iter()
            .copied()
            .filter(|e| c.map.part_of(e.id).is_some())
            .collect();
        let fed = c.feed(sheet, &parts)?;

        let circuit = Revision {
            name: format!("{} · {}", self.id, sheet.path),
            revision: u64::from_str_radix(&sheet.digest[..15], 16).unwrap_or(0),
            reference: 0,
            elements,
        };
        let mut experiment = Experiment::new(
            &format!("{} on {}", self.id, sheet.short(&self.observed)),
            &circuit,
            DC_NS,
            DC_NS,
        );
        experiment.probes = vec![meter_probe, Probe::current("source", source_id)];
        experiment.model_choices = parts
            .iter()
            .filter_map(|e| {
                let part = c.map.part_of(e.id)?;
                Some((
                    part.reference.clone(),
                    format!("{:?} as stated on {} {}", e.model, sheet.path, &sheet.digest[..12]),
                ))
            })
            .collect();
        Ok(Instrumented {
            circuit,
            experiment,
            map: c.map,
            left_out,
            observed,
            source: source_id,
            added,
            warnings: findings.warnings,
            fed,
        })
    }

    /// Run the `lince-network-instruments` experiment through `lince-network-solver` and read the
    /// meter and the source from its one operating point. The second value is what
    /// `lince-mixed-signal` was fed. The app runs the same steps apart ([`start_native`]).
    #[cfg(test)]
    pub fn run(&self, sheet: &Sheet, run: u64) -> Result<(Trace, Fed), String> {
        let (circuit, trace) = self.start(sheet, run)?;
        let results = solve(&circuit.circuit, &circuit.experiment);
        Ok((read_trace(trace, results)?, circuit.fed))
    }

    /// Everything a run fixes before it solves: the instrumented circuit, and the trace it will
    /// become, its two readings not yet read ([`read_trace`]).
    fn start(&self, sheet: &Sheet, run: u64) -> Result<(Instrumented, Trace), String> {
        let circuit = self.instrumented(sheet)?;
        let reference = self.reference.as_ref().map(|t| sheet.display(t));
        let source = self.source.as_ref();
        let trace = Trace {
            run,
            revision: None,
            inputs: BTreeMap::new(),
            observed: sheet.display(&self.observed),
            reference: reference.unwrap_or_default(),
            source: source.map(|s| sheet.display(&s.plus)).unwrap_or_default(),
            source_volts: source.map_or(0., |s| s.volts),
            load_ohms: self.meter.as_ref().and_then(|m| m.load_ohms),
            parasitics: self.parasitics.as_ref().map(Parasitics::line),
            volts: f64::NAN,
            source_amps: f64::NAN,
            sheet_digest: sheet.digest.clone(),
            conditions: self.conditions(),
            left_out: circuit.left_out.clone(),
            solver: "lince-network-instruments experiment on lince-network-solver, operating point"
                .to_owned(),
            experiment: format!("{:016x}", circuit.experiment.fingerprint()),
            mixed_signal: circuit.fed.line(),
            warnings: circuit.warnings.clone(),
        };
        Ok((circuit, trace))
    }

    /// The reference deck for the circuit as it now stands, generated here with locally written
    /// control commands, and the two vectors it prints: the observed voltage and the source
    /// current. Each node is named by its number and its first terminal, so a printed vector
    /// reads back to the sheet; in lower case, as ngspice prints every name.
    pub fn reference_deck(&self, sheet: &Sheet) -> Result<(String, [String; 2]), String> {
        let circuit = self.instrumented(sheet)?;
        let name = |node: Node| {
            if node == 0 {
                "0".to_owned()
            } else {
                circuit.map.label(sheet, node).to_ascii_lowercase()
            }
        };
        let mut cards = Vec::new();
        for e in &circuit.solved() {
            let (a, b) = (name(e.a), name(e.b));
            cards.push(match e.model {
                Model::Resistor { ohms } => format!("R{} {a} {b} {ohms}", e.id),
                Model::Voltage { volts } => format!("V{} {a} {b} DC {volts}", e.id),
                other => {
                    return Err(format!(
                        "element {} is {other:?}, which the reference deck does not write",
                        e.id
                    ));
                }
            });
        }
        let vectors = [
            format!("v({})", name(circuit.observed)),
            format!("i(v{})", circuit.source),
        ];
        let deck = ngspice::deck(
            &cards.join("\n"),
            &[
                Command::Op,
                Command::Print(vectors.to_vec()),
                Command::Quit,
            ],
        );
        Ok((deck, vectors))
    }
}

/// One native run: its readings and everything they depend on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    /// Its sequence number within the experiment.
    pub run: u64,
    /// The revision the draft was based on when the run started.
    pub revision: Option<String>,
    /// Original paths and digests, pointing to the exact bytes of each kept run.
    pub inputs: BTreeMap<String, String>,
    /// The observed terminal, as the builder reads it.
    pub observed: String,
    /// The reference, as the builder reads it.
    pub reference: String,
    /// The source's terminal, as the builder reads it.
    pub source: String,
    /// The source's output, volts.
    pub source_volts: f64,
    /// The meter's input resistance, ohms; `None` was an ideal observation.
    pub load_ohms: Option<f64>,
    /// The path selected from 12, or `None` for ideal wires.
    pub parasitics: Option<String>,
    /// The observed terminal relative to the reference, volts.
    pub volts: f64,
    /// The current into the source's positive terminal, amperes: the sign ngspice reports for
    /// `i(V)`, negative while the source delivers power.
    pub source_amps: f64,
    /// The digest of the sheet it was solved from.
    pub sheet_digest: String,
    /// [`Setup::conditions`] when it ran.
    pub conditions: String,
    /// Parts nothing connected to the reference, left unsolved.
    pub left_out: Vec<String>,
    /// What solved it.
    pub solver: String,
    /// The fingerprint of the `lince-network-instruments` experiment that ran.
    #[serde(default)]
    pub experiment: String,
    /// What `lince-mixed-signal` was fed from the same parts.
    #[serde(default)]
    pub mixed_signal: String,
    /// The design check's warnings, at terminals.
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Trace {
    /// How the meter observed.
    pub fn loading(&self) -> String {
        match self.load_ohms {
            Some(ohms) => format!("{ohms} Ω meter"),
            None => "ideal probe".to_owned(),
        }
    }

    /// Whether the trace answers the recipe's present question on the present sheet.
    pub fn current(&self, sheet_digest: &str, conditions: &str) -> bool {
        self.sheet_digest == sheet_digest && self.conditions == conditions
    }
}

/// Every signal of every kept trace, one line each, led by its value and the signal it is: the
/// observed terminal in volts, then the current the source draws in milliamperes, each followed by
/// its trace's [`compare`] row. The view shows each as its own named value, oldest trace first.
pub fn signals(traces: &[Trace], sheet_digest: &str, conditions: &str) -> Vec<String> {
    traces
        .iter()
        .zip(compare(traces, sheet_digest, conditions))
        .flat_map(|(t, row)| {
            [
                format!("{:.6} V at {} · {row}", t.volts, t.observed),
                format!(
                    "{:.6} mA drawn from source {} · {row}",
                    -t.source_amps * 1e3,
                    t.source
                ),
            ]
        })
        .collect()
}

/// Every trace side by side, each against the latest current ideal trace, each marked current or
/// stale for the present inputs. A stale trace stays here, readable against its own inputs.
pub fn compare(traces: &[Trace], sheet_digest: &str, conditions: &str) -> Vec<String> {
    let ideal = traces
        .iter()
        .rev()
        .find(|t| t.load_ohms.is_none() && t.current(sheet_digest, conditions));
    traces
        .iter()
        .map(|t| {
            let effect = match ideal {
                Some(base) if base.run != t.run && t.current(sheet_digest, conditions) => format!(
                    " · {:+.6} V and {:+.6} mA against the ideal run {}: the meter's own effect",
                    t.volts - base.volts,
                    (t.source_amps - base.source_amps) * 1e3,
                    base.run
                ),
                _ => String::new(),
            };
            format!(
                "run {} · {} · {} {:.6} V against {} · source {} {} V draws {:.6} mA · {}{}{} · {}",
                t.run,
                t.loading(),
                t.observed,
                t.volts,
                t.reference,
                t.source,
                t.source_volts,
                -t.source_amps * 1e3,
                t.parasitics.as_deref().unwrap_or("ideal wires"),
                if t.left_out.is_empty() {
                    String::new()
                } else {
                    format!(" · not connected: {}", t.left_out.join(", "))
                },
                effect,
                if t.current(sheet_digest, conditions) {
                    "current"
                } else {
                    "stale for the present inputs, kept with its own"
                }
            )
        })
        .collect()
}

/// The id a new experiment on `observed` takes: its terminal, made unique in the project.
pub fn fresh_id(session: &Session, sheet: &Sheet, observed: &Terminal) -> String {
    let shown = sheet.short(observed);
    let mut base: String = shown
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if base.is_empty() {
        base = "experiment".to_owned();
    }
    let mut id = base.clone();
    let mut n = 2;
    while session.bytes_of(&recipe_path(&id)).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The ids of every recipe of this schema the project carries, in path order.
pub fn experiments(session: &Session) -> Vec<String> {
    session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            let id = path
                .strip_prefix("experiments/")?
                .strip_suffix(".json")
                .filter(|id| !id.contains('.'))?;
            Setup::read(&staged.bytes).ok().map(|_| id.to_owned())
        })
        .collect()
}

/// A saved recipe.
pub fn open(session: &Session, id: &str) -> Result<Setup, String> {
    let path = recipe_path(id);
    let bytes = session
        .bytes_of(&path)
        .ok_or_else(|| format!("{path} is not in this project"))?;
    Setup::read(bytes)
}

/// Stage the recipe as a project source.
pub fn save(session: &mut Session, setup: &Setup) -> Result<(), String> {
    session
        .stage_source(&recipe_path(&setup.id), setup.to_bytes()?, Role::Source)
        .map_err(|e| e.to_string())
}

pub(crate) fn input_path(digest: &str) -> String {
    format!("experiments/inputs/{digest}.ref")
}

fn trace_inputs(kept: &[Trace]) -> BTreeSet<String> {
    kept.iter().flat_map(|t| t.inputs.values()).map(|d| input_path(d)).collect()
}

/// The experiment's saved traces, oldest first. A trace can be stale for the
/// open design while still being a valid answer to its original question.
pub fn traces(session: &Session, id: &str) -> Result<Vec<Trace>, String> {
    let path = traces_path(id);
    if session.bytes_of(&path).is_none() {
        return Ok(Vec::new());
    }
    let file = session.require_current(&path)?;
    let kept: Vec<Trace> = serde_json::from_slice(&file.bytes)
        .map_err(|e| format!("{path} could not be read: {e}"))?;
    if file.role != Role::Derived
        || file.inputs.iter().cloned().collect::<BTreeSet<_>>() != trace_inputs(&kept)
        || kept.iter().any(|t| !t.inputs.contains_key(&recipe_path(id)))
    {
        return Err(format!("{path} does not identify the inputs of each run"));
    }
    for input in &file.inputs {
        if !session.sources().get(input).is_some_and(|f| {
            f.role == Role::Reference && input_path(&f.digest) == *input
        }) {
            return Err(format!("The original input at {input} is missing or changed"));
        }
    }
    Ok(kept)
}

/// Freeze only the bytes actually read, once per distinct content. Live sheet
/// edits can then invalidate the deck and feed without deleting past readings.
fn keep_inputs(session: &mut Session, trace: &Trace) -> Result<(), String> {
    for (source, digest) in &trace.inputs {
        let input = input_path(digest);
        if let Some(copy) = session.sources().get(&input) {
            if copy.role != Role::Reference || copy.digest != *digest {
                return Err(format!("Cannot preserve {source} because {input} is occupied"));
            }
            continue;
        }
        let file = session.require_current(source)?;
        if file.digest != *digest {
            return Err(format!("{source} changed during the run"));
        }
        session.stage_source(&input, file.bytes.clone(), Role::Reference)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The experiment's one operating point, solved by `lince-network-solver` through
/// `lince-network-instruments`. Needs nothing of the session, so it runs on a thread of its own.
fn solve(circuit: &Revision, experiment: &Experiment) -> Result<Results, String> {
    experiment
        .run(circuit)
        .map_err(|e| format!("the experiment was refused: {e}"))
}

/// The meter and the source current, read from the solved operating point into `trace`.
fn read_trace(mut trace: Trace, results: Result<Results, String>) -> Result<Trace, String> {
    let results = results?;
    let ran = results
        .runs
        .first()
        .ok_or("the experiment ran no candidate")?;
    if let Some(stop) = &ran.stop {
        return Err(format!("the run stopped before its operating point: {stop:?}"));
    }
    let end = ran.end_ns().ok_or("the run recorded no sample")?;
    let read = |probe: usize, what: &str| {
        ran.value(probe, end)
            .ok_or_else(|| format!("the {what} could not be attached to the solved circuit"))
    };
    trace.volts = read(0, "meter")?;
    trace.source_amps = read(1, "source current")?;
    Ok(trace)
}

/// The id a native run is tracked under in the session's ledger, apart from its reference
/// comparison's.
fn native_experiment(id: &str) -> String {
    format!("{id}.native")
}

/// A native run, started: the circuit and experiment it solves, the trace it becomes, the exact
/// recipe and sheet it answers, and the session's claim on it.
///
/// It is solved apart from the session ([`NativeRun::solver`]) and lands only through
/// [`land_native`], as a worker's reply lands ([`Session::run_local`]'s two-step form): current
/// while what it read still holds, superseded — kept for Inspect, never adopted — once the recipe
/// or the sheet moved. A cancelled run is released ([`Session::stop`]) and never landed, so it
/// leaves the kept traces as they were.
pub struct NativeRun {
    id: String,
    circuit: Revision,
    experiment: Experiment,
    trace: Trace,
    fed: Fed,
    /// The recipe's digest when it started.
    recipe: String,
    /// The sheet's package path.
    sheet: String,
    /// The session's claim on it, which its landing answers.
    running: Running,
}

impl NativeRun {
    /// The solve itself, for a thread of its own.
    pub fn solver(&self) -> impl FnOnce() -> Result<Results, String> + Send + 'static {
        let (circuit, experiment) = (self.circuit.clone(), self.experiment.clone());
        move || solve(&circuit, &experiment)
    }

    /// The session's claim on it, to release when it is cancelled.
    pub fn running(&self) -> &Running {
        &self.running
    }
}

/// What starting a native run did.
pub enum NativeStart {
    /// Nothing is solved: the current result was made from exactly this recipe and sheet, which
    /// still hold. With it, the trace it kept.
    Reused {
        /// The current result.
        result: ObjectRef,
        /// The last trace kept, which that result made.
        trace: Option<Trace>,
    },
    /// Started: solve it, then land it.
    Started(NativeRun),
}

/// What landing a native run did.
pub enum NativeLanded {
    /// Current: kept with the earlier traces, numbered after them.
    Kept(Trace),
    /// What it read moved while it ran: kept against its own inputs for Inspect, never adopted
    /// and never a trace.
    Superseded(ObjectRef),
}

/// Start a native run on the recipe as saved and the sheet as it stands, through the session
/// ([`Session::start_local`]): its read set is the recipe and every sheet and parameter the
/// design is read from, so the same inputs reuse the current result instead of solving again,
/// and its result carries that evidence. The session must have been offered a runner that
/// grants [`JobKind::NativeDc`].
pub fn start_native(session: &mut Session, id: &str) -> Result<NativeStart, String> {
    let setup = open(session, id)?;
    let sheet = Sheet::of(session)?;
    let recipe = session
        .sources()
        .get(&recipe_path(id))
        .map(|staged| staged.digest.clone())
        .ok_or_else(|| format!("{} is not in this project", recipe_path(id)))?;
    let (circuit, mut trace) = setup.start(&sheet, 0)?;
    let read: BTreeMap<String, String> = std::iter::once(recipe_path(id))
        .chain(sheet.members())
        .map(|path| {
            let digest = session.require_current(&path)?.digest.clone();
            Ok::<_, String>((path, digest))
        })
        .collect::<Result<_, _>>()?;
    trace.inputs = read.clone();
    trace.revision = session.base().map(|r| r.0.clone());
    let spec = JobSpec::new(
        JobKind::NativeDc,
        read,
        serde_json::json!({ "experiment": native_experiment(id) }),
    );
    match session.start_local(spec).map_err(|e| e.to_string())? {
        Started::Reused(result) => Ok(NativeStart::Reused {
            result,
            trace: traces(session, id)?.into_iter().rev().find(|t| {
                t.inputs == trace.inputs && t.experiment == trace.experiment
                    && t.sheet_digest == trace.sheet_digest && t.conditions == trace.conditions
            }),
        }),
        Started::Running(running) => Ok(NativeStart::Started(NativeRun {
            id: id.to_owned(),
            circuit: circuit.circuit,
            experiment: circuit.experiment,
            trace,
            fed: circuit.fed,
            recipe,
            sheet: sheet.path,
            running,
        })),
    }
}

/// Land a solved native run through the session ([`Session::deliver`]), its trace as the
/// result's output: current, it is kept with the earlier traces, numbered after them;
/// superseded, it is kept for Inspect against its own inputs and is no trace. A failed solve
/// lands nothing and leaves the last good result current.
pub fn land_native(
    session: &mut Session,
    run: NativeRun,
    results: Result<Results, String>,
) -> Result<NativeLanded, String> {
    let NativeRun {
        id,
        trace,
        fed,
        recipe,
        sheet,
        running,
        ..
    } = run;
    let read = read_trace(trace, results);
    let outcome = match &read {
        Ok(trace) => Outcome::Completed {
            outputs: BTreeMap::from([(
                JobKind::NativeDc.outputs()[0].to_owned(),
                serde_json::to_vec_pretty(trace)
                    .map_err(|e| format!("the trace could not be written: {e}"))?,
            )]),
            diagnostics: Vec::new(),
            tool: None,
        },
        Err(why) => Outcome::Failed(why.clone()),
    };
    match session
        .deliver(Reply { running, outcome })
        .map_err(|e| e.to_string())?
    {
        Landed::Current { .. } => {}
        Landed::Superseded { result, .. } => return Ok(NativeLanded::Superseded(result)),
        Landed::Stale { reason } => return Err(read.err().unwrap_or(reason)),
    }
    let mut trace = read?;
    let digest = |path: &str| session.sources().get(path).map(|staged| staged.digest.clone());
    // The design as it stands now: its root and every sheet and parameter it is read from.
    let now = Sheet::of(session).ok();
    if digest(&recipe_path(&id)).as_deref() != Some(recipe.as_str())
        || now.as_ref().map(|s| (s.path.as_str(), s.digest.as_str()))
            != Some((sheet.as_str(), trace.sheet_digest.as_str()))
    {
        return Err(
            "the recipe or the sheet changed while this run was going: it answers inputs that \
             are gone, so nothing was kept; run again"
                .to_owned(),
        );
    }
    let mut kept = traces(session, &id)?;
    keep_inputs(session, &trace)?;
    trace.run = kept.last().map_or(1, |t| t.run + 1);
    kept.push(trace.clone());
    let bytes = serde_json::to_vec_pretty(&kept)
        .map_err(|e| format!("the traces could not be written: {e}"))?;
    let mut inputs = vec![recipe_path(&id)];
    inputs.extend(now.map_or_else(|| vec![sheet.clone()], |s| s.members()));
    // The generated subcircuit is its own derived member, apart from the recipe and the traces.
    if let Fed::Same(feed) = fed {
        session
            .stage_derived(
                &passive_path(&id),
                feed.text.into_bytes(),
                inputs.clone(),
                PRODUCER.to_owned(),
            )
            .map_err(|e| e.to_string())?;
    }
    session
        .stage_derived(
            &traces_path(&id),
            bytes,
            trace_inputs(&kept).into_iter().collect(),
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())?;
    Ok(NativeLanded::Kept(trace))
}

/// Run the native solver on the recipe as saved, in one step as `Run native solver` makes it:
/// the native kinds offered, [`start_native`], its solve, then [`land_native`]. A reused result
/// answers with the trace it kept; a superseded one is refused.
#[cfg(test)]
pub fn run_native(session: &mut Session, id: &str) -> Result<Trace, String> {
    session.offer(&tests::Native);
    let run = match start_native(session, id)? {
        NativeStart::Reused { trace, .. } => {
            return trace.ok_or_else(|| "reused, with no trace kept".to_owned());
        }
        NativeStart::Started(run) => run,
    };
    let results = (run.solver())();
    match land_native(session, run, results)? {
        NativeLanded::Kept(trace) => Ok(trace),
        NativeLanded::Superseded(result) => Err(format!("superseded: {result}")),
    }
}

/// The open experiment's checked circuit in one line: every node with its terminals, every part
/// with its element, what has no model at its pins, the design check's warnings and what
/// `lince-mixed-signal` is fed.
pub fn checked_line(session: &Session, id: &str) -> String {
    let (setup, sheet) = match (open(session, id), Sheet::of(session)) {
        (Ok(setup), Ok(sheet)) => (setup, sheet),
        (Err(why), _) | (_, Err(why)) => return why,
    };
    let Some(reference) = &setup.reference else {
        return "choose a reference to check the circuit against".to_owned();
    };
    let c = match Checked::of(&sheet, reference) {
        Ok(c) => c,
        Err(why) => return why,
    };
    let mut said = vec![c.line(&sheet)];
    said.extend(
        c.unsupported
            .iter()
            .map(|u| format!("unsupported · {}", u.line(&sheet))),
    );
    match setup.instrumented(&sheet) {
        Ok(i) => {
            said.push(format!(
                "the experiment adds {}, never the sheet",
                i.added.values().cloned().collect::<Vec<_>>().join(", ")
            ));
            said.push(format!("lince-mixed-signal · {}", i.fed.line()));
            said.extend(i.warnings.iter().map(|w| format!("warning · {w}")));
        }
        Err(why) => said.push(format!("not runnable yet · {why}")),
    }
    said.join(" | ")
}

/// What a reference run was asked, kept with it so its reply is compared with the native run of
/// the very same circuit and meter, and never with whatever the recipe says when it arrives.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// The vectors the deck prints: the observed voltage and the source current.
    pub vectors: [String; 2],
    /// The sheet's digest when it was asked.
    pub sheet_digest: String,
    /// [`Setup::conditions`] when it was asked.
    pub conditions: String,
    /// The meter's input resistance when it was asked.
    pub load_ohms: Option<f64>,
}

/// What the separate reference run found. Never mixed with the native traces.
#[derive(Clone, Debug, PartialEq)]
pub enum ReferenceResult {
    /// Not asked for yet.
    NotRun,
    /// Not run, or run without a usable answer. An **unverified** comparison, never a failure.
    Unverified {
        /// Why.
        reason: String,
    },
    /// Dispatched to the reviewed worker and not yet answered.
    Running {
        /// The runner's id for it.
        job: u64,
        /// The deck it runs.
        deck: String,
        /// What it was asked.
        asked: Asked,
    },
    /// Every printed value within 1 mV and 1 µA of the native trace.
    Agrees {
        /// What the tool printed.
        observed: BTreeMap<String, f64>,
        /// The native run it was compared with.
        against: u64,
        /// The solver and the version it ran as.
        solver: String,
    },
    /// At least one printed value outside its tolerance.
    Disagrees {
        /// The values outside, in words.
        outside: Vec<String>,
        /// The native run it was compared with.
        against: u64,
        /// The solver and the version it ran as.
        solver: String,
    },
    /// The tool ran and failed.
    Failed {
        /// What it said.
        reason: String,
    },
    /// Not run again: the current result was made from exactly these inputs, which still hold
    /// ([`Session::run_or_reuse`]).
    Reused {
        /// The current result reused.
        result: ObjectRef,
        /// Its kept comparison in words, or the result's name when none was kept for it.
        said: String,
    },
    /// The reply answers a sheet or recipe that changed after it was asked: kept against its own
    /// inputs for Inspect, and never compared or put in place of a newer result.
    Superseded {
        /// The result as kept.
        result: ObjectRef,
    },
}

impl ReferenceResult {
    /// The result in one line.
    pub fn line(&self) -> String {
        match self {
            ReferenceResult::NotRun => "not run · the native traces stand on their own".to_owned(),
            ReferenceResult::Unverified { reason } => {
                format!("unverified comparison, not a disagreement · {reason}")
            }
            ReferenceResult::Running { job, asked, .. } => format!(
                "running as job {job} · printing {} · the native traces are unchanged",
                asked.vectors.join(" ")
            ),
            ReferenceResult::Agrees {
                observed,
                against,
                solver,
            } => format!(
                "{solver} agrees with native run {against} within 1 mV and 1 µA · {}",
                observed
                    .iter()
                    .map(|(k, v)| format!("{k} = {v:.6}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ),
            ReferenceResult::Disagrees {
                outside,
                against,
                solver,
            } => {
                format!(
                    "{solver} disagrees with native run {against} · {}",
                    outside.join("; ")
                )
            }
            ReferenceResult::Failed { reason } => format!("the reference tool failed · {reason}"),
            ReferenceResult::Reused { said, .. } => format!("reused, inputs unchanged · {said}"),
            ReferenceResult::Superseded { result } => format!(
                "superseded · {result} answers a sheet or recipe that changed after it was \
                 asked; it is kept against its own inputs and never replaces a newer result · \
                 press Inspect to see what moved, then run the reference again"
            ),
        }
    }
}

/// Whether the reference run can happen here, and why not: the runner's own report for
/// `job.ngspice`, apart from anything the native solver says.
pub fn reference_availability(runner: &dyn Jobs) -> String {
    match runner
        .capabilities()
        .into_iter()
        .find(|c| c.id == JobKind::Ngspice.id())
    {
        Some(c) if c.available => "available · ngspice through the reviewed worker".to_owned(),
        Some(c) => format!(
            "unavailable · {}",
            c.reason.unwrap_or_else(|| "no reason recorded".to_owned())
        ),
        None => "unavailable · no configured runner offers job.ngspice".to_owned(),
    }
}

/// Offer the separate reference run: stage the locally generated deck beside the recipe and
/// dispatch it to the runner as its own job, unless the current result was made from exactly
/// these inputs ([`Session::run_or_reuse`]): then that result and its kept comparison stand,
/// [`ReferenceResult::Reused`], and nothing runs.
///
/// The deck travels in the job's settings as well as in its frozen read set, and the worker runs
/// it only when the two agree. Nothing here touches a native trace. A runner that cannot run
/// ngspice answers an [`ReferenceResult::Unverified`] comparison with its reason; the deck stays
/// staged so the same question can be asked again once a worker is available.
pub fn offer_reference(
    session: &mut Session,
    id: &str,
    runner: &dyn Jobs,
) -> Result<ReferenceResult, String> {
    let setup = open(session, id)?;
    let sheet = Sheet::of(session)?;
    let (deck, vectors) = setup.reference_deck(&sheet)?;
    let path = deck_path(id);
    session
        .stage_derived(
            &path,
            deck.clone().into_bytes(),
            std::iter::once(recipe_path(id))
                .chain(sheet.members())
                .collect(),
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())?;
    session.offer(runner);
    let read: BTreeMap<String, String> = std::iter::once(recipe_path(id))
        .chain(sheet.members())
        .chain([path.clone()])
        .filter_map(|p| {
            let digest = session.sources().get(&p)?.digest.clone();
            Some((p, digest))
        })
        .collect();
    let spec = JobSpec::new(
        JobKind::Ngspice,
        read,
        serde_json::json!({
            "experiment": format!("{id}.reference"),
            "deck": path,
            "deck_text": deck,
            "print": vectors.to_vec(),
        }),
    );
    let asked = Asked {
        vectors,
        sheet_digest: sheet.digest.clone(),
        conditions: setup.conditions(),
        load_ohms: setup.meter.as_ref().and_then(|m| m.load_ohms),
    };
    Ok(match session.run_or_reuse(spec, runner) {
        Ok(Started::Running(running)) => ReferenceResult::Running {
            job: running.id,
            deck,
            asked,
        },
        Ok(Started::Reused(result)) => ReferenceResult::Reused {
            said: kept_comparison(session, id, &result)
                .unwrap_or_else(|| format!("the current result {result}")),
            result,
        },
        Err(e) => ReferenceResult::Unverified {
            reason: e.to_string(),
        },
    })
}

/// The comparison kept for `result`, when the one staged was made from it.
fn kept_comparison(session: &Session, id: &str, result: &ObjectRef) -> Option<String> {
    let bytes = session.bytes_of(&reference_result_path(id))?;
    let kept: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if kept["result_object"].as_str() != Some(result.to_string().as_str()) {
        return None;
    }
    kept["result"].as_str().map(str::to_owned)
}

/// A reply from the reference worker, back on the Content thread.
///
/// It is delivered into the session first, after the runner's capabilities are offered again,
/// so a grant withdrawn while it ran adopts nothing. It is then compared with the native trace of
/// the same sheet, recipe question and meter it was asked about ([`Asked`]); a reply that answers
/// inputs that changed since is kept out of the comparison. A comparison that was made is staged
/// as `experiments/<id>.reference.json` with the solver and its version.
pub fn receive(
    session: &mut Session,
    id: &str,
    asked: &Asked,
    reply: Reply,
    runner: &dyn Jobs,
) -> ReferenceResult {
    session.offer(runner);
    let outcome = reply.outcome.clone();
    let landed = match session.deliver(reply) {
        Ok(landed) => landed,
        Err(e) => {
            return ReferenceResult::Unverified {
                reason: e.to_string(),
            };
        }
    };
    let current = match (&outcome, landed) {
        (Outcome::Completed { .. }, Landed::Stale { reason }) => {
            return ReferenceResult::Unverified { reason };
        }
        (_, Landed::Superseded { result, .. }) => return ReferenceResult::Superseded { result },
        (_, Landed::Current { result }) => Some(result),
        (_, Landed::Stale { .. }) => None,
    };
    if !matches!(outcome, Outcome::Completed { .. }) {
        return not_completed(&outcome);
    }
    let native = traces(session, id).ok().and_then(|kept| {
        kept.into_iter().rev().find(|t| {
            t.sheet_digest == asked.sheet_digest
                && t.conditions == asked.conditions
                && t.load_ohms == asked.load_ohms
        })
    });
    let Some(native) = native else {
        return ReferenceResult::Unverified {
            reason: "no native run of the same circuit and meter to compare with; run the native \
                     solver, then the reference"
                .to_owned(),
        };
    };
    let result = land(&outcome, &asked.vectors, &native);
    if matches!(
        result,
        ReferenceResult::Agrees { .. } | ReferenceResult::Disagrees { .. }
    ) && let Err(why) = keep_reference(session, id, &result, current.as_ref())
    {
        return ReferenceResult::Unverified {
            reason: format!("the comparison could not be kept: {why}"),
        };
    }
    result
}

/// The package path of the kept reference comparison.
pub fn reference_result_path(id: &str) -> String {
    format!("experiments/{id}.reference.json")
}

/// Stage a comparison with the solver and its version, derived from the recipe, the sheet and
/// the deck that ran, naming the job result it was made from so a reuse says it again.
fn keep_reference(
    session: &mut Session,
    id: &str,
    result: &ReferenceResult,
    from: Option<&ObjectRef>,
) -> Result<(), String> {
    let (solver, against) = match result {
        ReferenceResult::Agrees {
            solver, against, ..
        }
        | ReferenceResult::Disagrees {
            solver, against, ..
        } => (solver.clone(), *against),
        _ => return Ok(()),
    };
    let sheet = Sheet::of(session)?;
    let kept = serde_json::json!({
        "schema": "ailuros.reference-comparison/1",
        "solver": solver,
        "against_native_run": against,
        "result": result.line(),
        "result_object": from.map(ToString::to_string),
    });
    let bytes = serde_json::to_vec_pretty(&kept)
        .map_err(|e| format!("the comparison could not be written: {e}"))?;
    session
        .stage_derived(
            &reference_result_path(id),
            bytes,
            std::iter::once(recipe_path(id))
                .chain(sheet.members())
                .chain([deck_path(id)])
                .collect(),
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())
}

/// A reply that carries no printed block: a failure of the tool, or an unverified comparison.
fn not_completed(outcome: &Outcome) -> ReferenceResult {
    match outcome {
        Outcome::Failed(detail) => ReferenceResult::Failed {
            reason: detail.clone(),
        },
        other => ReferenceResult::Unverified {
            reason: other
                .refusal()
                .unwrap_or_else(|| "the reply carried nothing".to_owned()),
        },
    }
}

/// What a reply from the reference worker means against the native run it was asked about.
///
/// The printed block is read with [`ngspice::read_print`] and looked up in any case
/// ([`ngspice::printed`]): ngspice prints every name in lower case. Both vectors must be present.
/// A cancelled or unstarted run is unverified, and a run that failed is a failure of the tool —
/// neither is a disagreement. The solver and the version it ran as are recorded.
pub fn land(outcome: &Outcome, vectors: &[String; 2], native: &Trace) -> ReferenceResult {
    let Outcome::Completed { outputs, tool, .. } = outcome else {
        return not_completed(outcome);
    };
    let solver = match tool {
        Some(tool) => format!(
            "{} {}",
            tool.id,
            tool.version.as_deref().unwrap_or("(version not reported)")
        ),
        None => "an unnamed tool".to_owned(),
    };
    let printed = outputs.values().find_map(|bytes| {
        let text = std::str::from_utf8(bytes).ok()?;
        let values = ngspice::read_print(text).ok()?;
        vectors
            .iter()
            .all(|v| ngspice::printed(&values, v).is_some())
            .then_some(values)
    });
    let Some(observed) = printed else {
        return ReferenceResult::Unverified {
            reason: format!("the reply printed no {} block", vectors.join(" and ")),
        };
    };
    let mut outside = Vec::new();
    for (vector, native_value, tolerance) in [
        (&vectors[0], native.volts, VOLT_TOLERANCE),
        (&vectors[1], native.source_amps, AMP_TOLERANCE),
    ] {
        match ngspice::printed(&observed, vector) {
            Some(found) if (found - native_value).abs() <= tolerance => {}
            Some(found) => outside.push(format!(
                "{vector} is {found:.9}, {:.9} from the native {native_value:.9} (tolerance \
                 {tolerance})",
                (found - native_value).abs()
            )),
            None => outside.push(format!("{vector} was not printed")),
        }
    }
    if outside.is_empty() {
        ReferenceResult::Agrees {
            observed,
            against: native.run,
            solver,
        }
    } else {
        ReferenceResult::Disagrees {
            outside,
            against: native.run,
            solver,
        }
    }
}

/// The **New experiment** controls, mounted in the Ailuros Project Castle over its session.
///
/// Accessible names: the buttons `New experiment`, `Choose reference`, `Add virtual source`, `Add
/// meter`, `Remove meter`, `Change part value`, `Run native solver`, `Cancel run`, `Run
/// reference`, `Compare equivalent`, `Request battery current`, `Compile circuit`, `Run
/// compiled circuit`, and the studies' `Operating point`, `Transient`, `Frequency response`,
/// `Noise` and `Compare study with ngspice`, and the instruments' buttons ([`super::instruments`]);
/// the inputs `Experiment terminal`, `Reference
/// terminal`, `Source terminal`, `Source volts`, `Meter input resistance`, `Parasitics path`, `Part`,
/// `Part value`,
/// `Equivalent meter`, `Held-out load`, `Lamp copy`, `Temperature`, `Run span`, `Watch terminal`,
/// `Crossing volts`, `Display frame`, `Limit part`, `Limit watts`, `Limit for`, `Drive source`, `Study output`, `From frequency`, `To frequency`, `Points` and
/// `Agreement`; the
/// labels `Experiment setup`, `Checked circuit`, `Physical parasitics`, `Reference availability`,
/// `Reference result` and `Experiment notice`; and the values `Experiment reading`, `Equivalent
/// comparison`, `Equivalent coverage`, `Solve groups`, `Compile findings`, `Compiled run`,
/// `Rating checks` ([`super::compiled::kept_limits`]), `Circuit study`, `Study exposure`, `Study reference` and one `Trace` per signal of each kept
/// trace ([`signals`]) ([`super::study`]), the instruments' inputs and values
/// ([`super::instruments`]), and the fault trial's ([`super::trial`]).
///
/// `runner` composes the installation's job runner (the Castle's Tools); the reference run is
/// dispatched through it and nowhere else.
pub(crate) fn view(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    shared: Rc<Shared>,
    runner: fn(&mut World) -> Box<dyn Jobs>,
) -> NodeIdx {
    let body = look::column(w, parent, look::CASTLE_GAP);
    // The experiment this view shows: the last one the project carries until the builder starts
    // another. The recipe and traces themselves live in the session, so every view agrees.
    let opened = experiments(&shared.session.borrow()).pop();
    let current: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(opened));
    let notice = w.signal(Arc::<str>::from(
        "Select a sheet terminal, or type one, and press New experiment.",
    ));
    let reference: Rc<RefCell<ReferenceResult>> = Rc::new(RefCell::new(ReferenceResult::NotRun));
    // The last terminal-equivalent comparison, kept with the sheet it was taken from.
    let compared: Rc<RefCell<Option<Comparison>>> = Rc::new(RefCell::new(None));
    // The design last compiled into solve groups, and the lines of its last run.
    let compiled: Rc<RefCell<Option<Compiled>>> = Rc::new(RefCell::new(None));
    let last_run: Rc<RefCell<Option<(String, Vec<String>)>>> = Rc::new(RefCell::new(None));
    // The last circuit study and its comparison with ngspice.
    let studied: Rc<super::study::Kept> = Rc::default();
    // The instruments the view shows: the last the project carries until the builder starts
    // another.
    let instruments = Rc::new(super::instruments::Held::opened(&shared.session.borrow()));

    if !w.is_inert(item) {
        let field = |w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32| {
            look::input(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fixed(width)),
                name,
                initial,
                64,
            )
        };

        let row = look::wrap_row(w, body);
        let terminal = field(w, row, "Experiment terminal", "", 110.);
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "New experiment", move |w| {
                let typed = look::field_text(w, terminal);
                let selection = shared.selected();
                let said = {
                    let mut session = shared.session.borrow_mut();
                    new_experiment(&mut session, &typed, selection.as_ref()).map(|(id, said)| {
                        *current.borrow_mut() = Some(id);
                        said
                    })
                };
                finish(w, &shared, notice, said);
            });
        }

        let row = look::wrap_row(w, body);
        let reference_field = field(w, row, "Reference terminal", "RET", 110.);
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Choose reference", move |w| {
                let typed = look::field_text(w, reference_field);
                let said = edit(&shared, &current, |setup, sheet| {
                    let terminal = sheet.resolve(&typed)?;
                    let shown = sheet.display(&terminal);
                    setup.reference = Some(terminal);
                    Ok(format!("{shown} is the reference, node 0 of every run"))
                });
                finish(w, &shared, notice, said);
            });
        }

        let row = look::wrap_row(w, body);
        let source_field = field(w, row, "Source terminal", "VIN", 110.);
        let volts_field = field(w, row, "Source volts", "5 V", 80.);
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Add virtual source", move |w| {
                let typed = look::field_text(w, source_field);
                let volts = look::field_text(w, volts_field);
                let said = edit(&shared, &current, |setup, sheet| {
                    let volts = quantity(&volts, "V")?;
                    let plus = sheet.resolve(&typed)?;
                    let shown = sheet.display(&plus);
                    setup.source = Some(SourceSpec { plus, volts });
                    Ok(format!(
                        "an ideal {volts} V virtual source from {shown} to the reference · it \
                         belongs to this experiment, never to the design"
                    ))
                });
                finish(w, &shared, notice, said);
            });
        }

        let row = look::wrap_row(w, body);
        let load_field = field(w, row, "Meter input resistance", "", 110.);
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Add meter", move |w| {
                let typed = look::field_text(w, load_field);
                let said = edit(&shared, &current, |setup, sheet| {
                    let load_ohms = if typed.is_empty() {
                        None
                    } else {
                        let ohms = quantity(&typed, "Ω")?;
                        if ohms <= 0. {
                            return Err(format!("{typed} is not a positive input resistance"));
                        }
                        Some(ohms)
                    };
                    setup.meter = Some(MeterSpec { load_ohms });
                    Ok(format!(
                        "a meter on {} against the reference · {}",
                        sheet.display(&setup.observed),
                        match load_ohms {
                            Some(ohms) => format!(
                                "its {ohms} Ω input resistance is one element of the circuit"
                            ),
                            None => "ideal: it adds nothing to the circuit".to_owned(),
                        }
                    ))
                });
                finish(w, &shared, notice, said);
            });
        }
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Remove meter", move |w| {
                let said = edit(&shared, &current, |setup, _| {
                    setup.meter = None;
                    Ok("the meter and any load it added are gone from the circuit".to_owned())
                });
                finish(w, &shared, notice, said);
            });
        }

        // Physical parasitics only when selected from 12: a kept supply and return path enters
        // the circuit, one element per segment; Ideal wires takes it out again. Earlier traces
        // stay, marked as asking another question.
        let row = look::wrap_row(w, body);
        let path_field = field(w, row, "Parasitics path", "", 110.);
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Include parasitics", move |w| {
                let typed = look::field_text(w, path_field);
                let chosen = select_parasitics(&shared.session.borrow(), &typed);
                let said = chosen.and_then(|path| {
                    edit(&shared, &current, |setup, _| {
                        let said = format!(
                            "{} · each segment is one element in series with the source's leads",
                            path.line()
                        );
                        setup.parasitics = Some(path);
                        Ok(said)
                    })
                });
                finish(w, &shared, notice, said);
            });
        }
        {
            let (shared, current) = (shared.clone(), current.clone());
            look::button(w, row, "Ideal wires", move |w| {
                let said = edit(&shared, &current, |setup, _| {
                    setup.parasitics = None;
                    Ok("ideal wires: no segment of a traced path is in the circuit".to_owned())
                });
                finish(w, &shared, notice, said);
            });
        }

        // A part of the sheet changed from the experiment: one guarded edit of the project's own
        // sheet, through the Castle like every other editor's. Earlier traces stay, stale.
        //
        // The value is typed as the Lince value field reads it, SI with its unit (`2 kΩ`). Enter
        // or `Change part value` first shows the quantity and the sheet `Value` it would write;
        // the next press, with the same part, text and draft, commits only what was shown, and
        // the written `Value` is read back from the sheet.
        let row = look::wrap_row(w, body);
        let part_field = field(w, row, "Experiment part", "R2", 70.);
        let value_field = field(w, row, "Part value", "", 80.);
        {
            let shared = shared.clone();
            let shown: Rc<RefCell<Option<ShownValue>>> = Rc::default();
            let change = move |w: &mut World| {
                let part = look::field_text(w, part_field).trim().to_owned();
                let typed = look::field_text(w, value_field).trim().to_owned();
                let generation = shared.session.borrow().generation();
                let ready = {
                    let session = shared.session.borrow();
                    typed_part_value(&session, &part, &typed).and_then(
                        |(quantity, unit, written)| {
                            let edit = part_value_edit(&session, &part, &written)?;
                            Ok((quantity, unit, written, edit))
                        },
                    )
                };
                let (quantity, unit, written, edit) = match ready {
                    Ok(ready) => ready,
                    Err(why) => {
                        shown.replace(None);
                        return finish(w, &shared, notice, Err(why));
                    }
                };
                let now = (part.clone(), typed.clone(), generation);
                if shown.borrow().as_ref() != Some(&now) {
                    shown.replace(Some(now));
                    return finish(
                        w,
                        &shared,
                        notice,
                        Ok(format!(
                            "{part}: {typed} is {quantity} {unit}, written to the sheet as Value \
                             {written} · shown, not committed: press Enter or Change part value \
                             again to commit"
                        )),
                    );
                }
                shown.replace(None);
                let sheet_now = || Sheet::of(&shared.session.borrow()).map(|s| s.digest);
                let before = sheet_now();
                let castle = crate::driver::ailuros_project::view_of(w, item);
                let said = match castle {
                    None => Err("this view is not mounted in a Castle".to_owned()),
                    Some(castle) => {
                        let what = format!("{part} is now {written}");
                        crate::driver::ailuros_project::apply_edit(w, &castle, &shared, &what, edit);
                        if sheet_now() == before {
                            Err(format!(
                                "the sheet was not changed: the Castle's notice says why ({what} \
                                 was asked)"
                            ))
                        } else {
                            match written_value(&shared.session.borrow(), &part) {
                                Some((text, read))
                                    if text == written && read == quantity =>
                                {
                                    Ok(format!(
                                        "{what} on the sheet · its Value {text} reads back as \
                                         {read} {unit} · every earlier trace stays, stale for \
                                         the new input"
                                    ))
                                }
                                found => Err(format!(
                                    "the sheet changed but {part}'s Value does not read back as \
                                     {written} ({quantity} {unit}): it is {}",
                                    found.map_or_else(
                                        || "unreadable".to_owned(),
                                        |(text, _)| text
                                    )
                                )),
                            }
                        }
                    }
                };
                finish(w, &shared, notice, said);
            };
            let submitted = change.clone();
            look::on_submit(w, value_field, move |w| submitted(w));
            look::button(w, row, "Change part value", change);
        }

        let row = look::wrap_row(w, body);
        // The native runs this view started: `Cancel run` drops the one going.
        let runs = Rc::new(NativeRuns::default());
        held(w);
        {
            let (shared, current, runs) = (shared.clone(), current.clone(), runs.clone());
            look::button(w, row, "Run native solver", move |w| {
                let Some(id) = current.borrow().clone() else {
                    return finish(
                        w,
                        &shared,
                        notice,
                        Err("press New experiment on a terminal first".to_owned()),
                    );
                };
                let jobs = runner(w);
                let started = {
                    let mut session = shared.session.borrow_mut();
                    session.offer(&*jobs);
                    start_native(&mut session, &id)
                };
                let run = match started {
                    Ok(NativeStart::Started(run)) => run,
                    Ok(NativeStart::Reused { result, trace }) => {
                        // The same recipe and sheet: nothing is solved, the kept answer stands.
                        let said = match trace {
                            Some(t) => {
                                if let Err(why) = adopt_reading(&shared, &id, &t) {
                                    return finish(w, &shared, notice, Err(why));
                                }
                                format!(
                                    "reused, inputs unchanged · run {} · {} · {:.6} V · {result}",
                                    t.run,
                                    t.loading(),
                                    t.volts
                                )
                            }
                            None => {
                                shared.work.reading.borrow_mut().take();
                                return finish(w, &shared, notice,
                                    Err(format!("no matching trace for reused result {result}")));
                            }
                        };
                        return finish(w, &shared, notice, Ok(said));
                    }
                    Err(why) => return finish(w, &shared, notice, Err(why)),
                };
                let serial = runs.begin();
                let solver = run.solver();
                let gate = held(w).gate.borrow().clone();
                let (landing, ran) = (shared.clone(), runs.clone());
                crate::study_waiter::wait(
                    w,
                    move || {
                        if let Some(gate) = gate {
                            gate.wait();
                        }
                        solver()
                    },
                    move |w, results| {
                        // A run cancelled, or replaced by a newer one, is read and dropped.
                        if !ran.lands(serial) {
                            // Its claim is released, so its reply adopts nothing.
                            let _ = landing.session.borrow_mut().stop(run.running());
                            w.set(
                                notice,
                                Arc::from(
                                    "cancelled · its reply was dropped and nothing was kept from it",
                                ),
                            );
                            return;
                        }
                        let jobs = runner(w);
                        let landed = {
                            let mut session = landing.session.borrow_mut();
                            session.offer(&*jobs);
                            land_native(&mut session, run, results)
                        };
                        let said = match landed {
                            Ok(NativeLanded::Kept(t)) => {
                                if let Err(why) = adopt_reading(&landing, &id, &t) {
                                    return finish(w, &landing, notice, Err(why));
                                }
                                Ok(format!(
                                    "run {} · {} · {:.6} V · kept beside the earlier traces",
                                    t.run,
                                    t.loading(),
                                    t.volts
                                ))
                            }
                            Ok(NativeLanded::Superseded(result)) => {
                                // Kept for Inspect; the line tells the builder to press it.
                                crate::driver::ailuros_project::superseded::kept(
                                    w, &landing, &result,
                                );
                                Ok(format!(
                                    "superseded · {result} answers a recipe or sheet that \
                                     changed while it ran; it is kept against its own inputs \
                                     and is no trace · press Inspect to see what moved, then \
                                     run again"
                                ))
                            }
                            Err(why) => Err(why),
                        };
                        finish(w, &landing, notice, said);
                    },
                );
                finish(
                    w,
                    &shared,
                    notice,
                    Ok("running · Cancel run stops it and nothing is kept from it".to_owned()),
                );
            });
        }
        {
            let (shared, runs) = (shared.clone(), runs.clone());
            look::button(w, row, "Cancel run", move |w| {
                let said = if runs.cancel() {
                    Ok("cancelled · nothing is kept from a cancelled run; the earlier traces are \
                        as they were"
                        .to_owned())
                } else {
                    Err("no native run is going".to_owned())
                };
                finish(w, &shared, notice, said);
            });
        }
        {
            let (shared, current, reference) =
                (shared.clone(), current.clone(), reference.clone());
            look::button(w, row, "Run reference", move |w| {
                let id = current.borrow().clone();
                let jobs = runner(w);
                let said = match id {
                    None => Err("press New experiment on a terminal first".to_owned()),
                    Some(id) => {
                        let offered = {
                            let mut session = shared.session.borrow_mut();
                            offer_reference(&mut session, &id, &*jobs)
                        };
                        offered.map(|result| {
                            let line = result.line();
                            let pending = match &result {
                                ReferenceResult::Running { job, asked, .. } => {
                                    Some((*job, asked.clone()))
                                }
                                _ => None,
                            };
                            *reference.borrow_mut() = result;
                            if let Some((job, asked)) = pending {
                                // The reply comes back on the Content thread in a later turn,
                                // to this landing, registered before that turn can run.
                                let (shared, reference) = (shared.clone(), reference.clone());
                                super::worker::on_reply(w, job, move |w, reply| {
                                    let jobs = runner(w);
                                    let landed = {
                                        let mut session = shared.session.borrow_mut();
                                        receive(&mut session, &id, &asked, reply, &*jobs)
                                    };
                                    if let ReferenceResult::Superseded { result } = &landed {
                                        // Kept for Inspect; the line tells the builder to press
                                        // it.
                                        crate::driver::ailuros_project::superseded::kept(
                                            w, &shared, result,
                                        );
                                    }
                                    *reference.borrow_mut() = landed;
                                    shared.changed(w);
                                });
                            }
                            format!("reference run · {line}")
                        })
                    }
                };
                finish(w, &shared, notice, said);
            });
        }

        // `divider_equivalent`: the selected circuit reduced at its terminal and reference, then
        // the original and the substitute asked the same three questions.
        let row = look::wrap_row(w, body);
        let meter_field = field(w, row, "Equivalent meter", "1 kΩ", 80.);
        let held_field = field(w, row, "Held-out load", "2 kΩ", 80.);
        {
            let (shared, current, compared) = (shared.clone(), current.clone(), compared.clone());
            look::button(w, row, "Compare equivalent", move |w| {
                let meter = look::field_text(w, meter_field);
                let held = look::field_text(w, held_field);
                let said = (|| -> Result<String, String> {
                    let id = current
                        .borrow()
                        .clone()
                        .ok_or("press New experiment on a terminal first")?;
                    let (meter, held) = (quantity(&meter, "Ω")?, quantity(&held, "Ω")?);
                    let c = super::equivalent::compare(&shared.session.borrow(), &id, meter, held)?;
                    let verdict = if c.departures().is_empty() {
                        "agrees"
                    } else {
                        "departs"
                    };
                    let said = format!(
                        "equivalent compared · {:.6} V behind {:.6} Ω · the substitute {verdict}",
                        c.thevenin.open_volts, c.thevenin.ohms
                    );
                    *compared.borrow_mut() = Some(c);
                    Ok(said)
                })();
                finish(w, &shared, notice, said);
            });
        }

        // A request for the battery's current: from a lamp copy when one is typed, else from the
        // divider and its equivalent. Each model answers only what it holds.
        let row = look::wrap_row(w, body);
        let copy_field = field(w, row, "Lamp copy", "", 70.);
        {
            let (shared, current, compared) = (shared.clone(), current.clone(), compared.clone());
            look::button(w, row, "Request battery current", move |w| {
                let copy = look::field_text(w, copy_field);
                let said = if copy.trim().is_empty() {
                    match (current.borrow().clone(), &*compared.borrow()) {
                        (None, _) => Err("press New experiment on a terminal first".to_owned()),
                        (_, None) => Err("press Compare equivalent first".to_owned()),
                        (Some(id), Some(c)) => super::equivalent::battery_current(
                            &shared.session.borrow(),
                            &id,
                            c,
                        )
                        .map(|(_, _, line)| line),
                    }
                } else {
                    copy.trim()
                        .parse::<usize>()
                        .ok()
                        .filter(|n| *n >= 1)
                        .ok_or_else(|| format!("{copy} is not a lamp copy number"))
                        .and_then(|n| {
                            shared.work.lamps.borrow().internal_current(n - 1).map(|amps| {
                                format!(
                                    "lamp copy {n} battery current {:.6} mA, from its active \
                                     circuit",
                                    amps * 1e3
                                )
                            })
                        })
                };
                finish(w, &shared, notice, said);
            });
        }

        // The design compiled into solve groups at the typed reference, and run: any drawn
        // network, Small circuit's divider, the filter and the powered lamp among them.
        let row = look::wrap_row(w, body);
        // Every characterized part is evaluated at this temperature; nothing defaults to one.
        let temperature_field = field(w, row, "Temperature", "27 °C", 80.);
        {
            let (shared, compiled) = (shared.clone(), compiled.clone());
            look::button(w, row, "Compile circuit", move |w| {
                let typed = look::field_text(w, reference_field);
                let temperature = look::field_text(w, temperature_field);
                let said = (|| -> Result<String, String> {
                    let conditions = super::study::temperature(&temperature)?;
                    let session = shared.session.borrow();
                    let sheet = Sheet::of(&session)?;
                    let reference = sheet.resolve(&typed)?;
                    let mut c = super::compiled::compile(&sheet, &reference, conditions)?;
                    c.gaps = super::study::model_gaps(&session, &sheet);
                    let line = c.summary();
                    *compiled.borrow_mut() = Some(c);
                    Ok(line)
                })();
                finish(w, &shared, notice, said);
            });
        }
        let span_field = field(w, row, "Run span", "5 ms", 80.);
        let watch_field = field(w, row, "Watch terminal", "", 110.);
        let crossing_field = field(w, row, "Crossing volts", "", 80.);
        // The rate a display reads the run at: empty reads it once, at its end. A trigger's
        // edges are located by the solver, so no frame moves one.
        let frame_field = field(w, row, "Display frame", "", 80.);
        // A synthetic continuous power limit watched through the run (`Blink.lingua`): the part as
        // Compiled run reads it, the limit and how long the power must stay above it. Each run
        // with a limit is kept with the project beside the ones before.
        let limit_part_field = field(w, row, "Limit part", "", 70.);
        let limit_watts_field = field(w, row, "Limit watts", "", 80.);
        let limit_for_field = field(w, row, "Limit for", "", 80.);
        {
            let (shared, compiled, last_run) = (shared.clone(), compiled.clone(), last_run.clone());
            look::button(w, row, "Run compiled circuit", move |w| {
                let span = look::field_text(w, span_field);
                let watch = look::field_text(w, watch_field);
                let crossing = look::field_text(w, crossing_field);
                let frame = look::field_text(w, frame_field);
                let limit_part = look::field_text(w, limit_part_field);
                let limit_watts = look::field_text(w, limit_watts_field);
                let limit_for = look::field_text(w, limit_for_field);
                let said = (|| -> Result<String, String> {
                    let seconds = quantity(&span, "s")?;
                    if !(seconds.is_finite() && seconds >= 0.) {
                        return Err(format!("{span} is not a span of time"));
                    }
                    let frame_ns = if frame.trim().is_empty() {
                        None
                    } else {
                        let frame_s = quantity(&frame, "s")?;
                        if !(frame_s.is_finite() && frame_s > 0.) {
                            return Err(format!("{frame} is not a display frame"));
                        }
                        Some(((frame_s * 1e9).round() as u64).max(1))
                    };
                    let level = if crossing.trim().is_empty() {
                        None
                    } else {
                        Some(quantity(&crossing, "V")?)
                    };
                    let limits = if limit_part.trim().is_empty() {
                        if !(limit_watts.trim().is_empty() && limit_for.trim().is_empty()) {
                            return Err("a limit is on a part; type Limit part".to_owned());
                        }
                        Vec::new()
                    } else {
                        let watts = quantity(&limit_watts, "W")?;
                        let for_s = quantity(&limit_for, "s")?;
                        if !(for_s.is_finite() && for_s >= 0.) {
                            return Err(format!("{limit_for} is not a span of time"));
                        }
                        vec![super::compiled::Limit {
                            part: limit_part.trim().to_owned(),
                            watts,
                            for_ns: (for_s * 1e9).round() as u64,
                        }]
                    };
                    let sheet = Sheet::of(&shared.session.borrow())?;
                    let watched = if watch.trim().is_empty() {
                        None
                    } else {
                        Some(sheet.resolve(&watch)?)
                    };
                    if watched.is_none() && level.is_some() {
                        return Err("a crossing is watched at a terminal; type one".to_owned());
                    }
                    let mut slot = compiled.borrow_mut();
                    let c = slot.as_mut().ok_or("press Compile circuit first")?;
                    let span_ns = (seconds * 1e9).round() as u64;
                    let ran = c.run_limited(
                        &sheet,
                        span_ns,
                        watched.as_ref().map(|t| (t, level)),
                        frame_ns,
                        &limits,
                    )?;
                    let lines = ran.lines();
                    let mut said = format!("ran the compiled circuit · {}", lines.join(" · "));
                    *last_run.borrow_mut() = Some((c.digest.clone(), lines));
                    if !ran.limits.is_empty() {
                        let count = super::compiled::keep_limits(
                            &mut shared.session.borrow_mut(),
                            &sheet,
                            c,
                            &ran,
                        )?;
                        said.push_str(&format!(
                            " · kept with the project, {count} rating check(s) in {}",
                            super::compiled::LIMITS_PATH
                        ));
                    }
                    Ok(said)
                })();
                finish(w, &shared, notice, said);
            });
        }

        // Operating point, transient, frequency response and noise at the typed temperature,
        // and the operating point compared with ngspice.
        let fields = super::study::Fields {
            reference: reference_field,
            temperature: temperature_field,
            span: span_field,
            watch: watch_field,
            crossing: crossing_field,
        };
        super::study::controls(w, body, &shared, fields, notice, runner, &studied);

        // Probes, scope, spectrum, triggers, sweeps and assertions on the same design, at the
        // same reference and temperature.
        let fields = super::instruments::Fields {
            reference: reference_field,
            temperature: temperature_field,
        };
        super::instruments::controls(w, body, &shared, fields, notice, &instruments);
        // An open, a short or a drift injected into a trial of those instruments.
        super::trial::controls(w, body, item, &shared, notice, &instruments);
    }

    {
        let (shared, current) = (shared.clone(), current.clone());
        look::status(w, body, "Experiment setup", move |w| {
            let _ = w.get(shared.turn);
            Arc::from(describe(&shared, &current))
        });
    }
    {
        let (shared, current) = (shared.clone(), current.clone());
        look::status(w, body, "Checked circuit", move |w| {
            let _ = w.get(shared.turn);
            let Some(id) = current.borrow().clone() else {
                return Arc::from("no experiment yet");
            };
            Arc::from(checked_line(&shared.session.borrow(), &id))
        });
    }
    {
        let (shared, current) = (shared.clone(), current.clone());
        crate::driver::ailuros_project::value(w, body, "Experiment reading", move |w| {
            let _ = w.get(shared.turn);
            let Some(id) = current.borrow().clone() else {
                return Arc::from("no experiment yet");
            };
            let session = shared.session.borrow();
            Arc::from(match traces(&session, &id) {
                Ok(kept) => match kept.last() {
                    // The reading first, so it is the figure the value states.
                    Some(t) => format!(
                        "{:.6} V at {} against {} · source draws {:.6} mA · run {} · {} · {} · \
                         lince-mixed-signal {}",
                        t.volts,
                        t.observed,
                        t.reference,
                        -t.source_amps * 1e3,
                        t.run,
                        t.loading(),
                        t.solver,
                        t.mixed_signal
                    ),
                    None => "not run yet".to_owned(),
                },
                Err(why) => why,
            })
        });
    }
    {
        // One named value per signal of each kept trace, so each reads, copies and focuses on
        // its own: the observed volts and the source's milliamperes.
        let (shared, current) = (shared.clone(), current.clone());
        let host = look::column(w, body, 2.);
        look::keyed(
            w,
            host,
            move |w| {
                let _ = w.get(shared.turn);
                let Some(id) = current.borrow().clone() else {
                    return vec!["no traces yet".to_owned()];
                };
                let session = shared.session.borrow();
                let compared = (|| -> Result<Vec<String>, String> {
                    let setup = open(&session, &id)?;
                    let sheet = Sheet::of(&session)?;
                    Ok(signals(
                        &traces(&session, &id)?,
                        &sheet.digest,
                        &setup.conditions(),
                    ))
                })();
                match compared {
                    Ok(rows) if rows.is_empty() => vec!["no traces yet".to_owned()],
                    Ok(rows) => rows,
                    Err(why) => vec![why],
                }
            },
            |w, parent, line: &String| {
                let text: Arc<str> = Arc::from(line.as_str());
                crate::driver::ailuros_project::value(w, parent, "Trace", move |_| text.clone())
            },
        );
    }
    {
        let (shared, current) = (shared.clone(), current.clone());
        look::status(w, body, "Physical parasitics", move |w| {
            let _ = w.get(shared.turn);
            let id = current.borrow().clone();
            let session = shared.session.borrow();
            Arc::from(match id.and_then(|id| open(&session, &id).ok()) {
                Some(setup) => parasitics_status(&session, &setup),
                None => "none selected · ideal wires; a path traced in 12 enters the circuit \
                         only when it is selected"
                    .to_owned(),
            })
        });
    }
    {
        let shared = shared.clone();
        look::status(w, body, "Reference availability", move |w| {
            let _ = w.get(shared.turn);
            let jobs = runner(w);
            Arc::from(reference_availability(&*jobs))
        });
    }
    {
        let (shared, reference) = (shared.clone(), reference.clone());
        look::status(w, body, "Reference result", move |w| {
            let _ = w.get(shared.turn);
            Arc::from(reference.borrow().line())
        });
    }
    {
        let (shared, compared) = (shared.clone(), compared.clone());
        crate::driver::ailuros_project::value(w, body, "Equivalent comparison", move |w| {
            let _ = w.get(shared.turn);
            let now = Sheet::of(&shared.session.borrow()).map(|s| s.digest);
            Arc::from(match &*compared.borrow() {
                None => "not compared · press Compare equivalent".to_owned(),
                Some(c) if now.as_deref() == Ok(c.sheet_digest.as_str()) => c.line(),
                Some(c) => format!(
                    "{} · stale: the sheet changed since it was taken",
                    c.line()
                ),
            })
        });
    }
    {
        // What the substitution covers and what it costs, beside the comparison.
        let (shared, compared) = (shared.clone(), compared.clone());
        crate::driver::ailuros_project::value(w, body, "Equivalent coverage", move |w| {
            let _ = w.get(shared.turn);
            Arc::from(match &*compared.borrow() {
                None => "not compared · press Compare equivalent".to_owned(),
                Some(c) => c.coverage_line(),
            })
        });
    }
    {
        // The compiled design's solve groups and findings, said stale once the design changed.
        let stale = |shared: &Rc<Shared>, digest: &str| {
            !Sheet::of(&shared.session.borrow()).is_ok_and(|sheet| sheet.digest == digest)
        };
        let (shared_findings, compiled_findings) = (shared.clone(), compiled.clone());
        let shared_run = shared.clone();
        let (shared, compiled) = (shared.clone(), compiled.clone());
        crate::driver::ailuros_project::value(w, body, "Solve groups", move |w| {
            let _ = w.get(shared.turn);
            Arc::from(match &*compiled.borrow() {
                None => "not compiled · press Compile circuit".to_owned(),
                Some(c) if stale(&shared, &c.digest) => {
                    format!("{} · stale for the present design", c.groups_line())
                }
                Some(c) => c.groups_line(),
            })
        });
        crate::driver::ailuros_project::value(w, body, "Compile findings", move |w| {
            let _ = w.get(shared_findings.turn);
            Arc::from(match &*compiled_findings.borrow() {
                None => "not compiled · press Compile circuit".to_owned(),
                Some(c) if stale(&shared_findings, &c.digest) => {
                    format!("{} · stale for the present design", c.findings_line())
                }
                Some(c) => c.findings_line(),
            })
        });
        crate::driver::ailuros_project::value(w, body, "Compiled run", move |w| {
            let _ = w.get(shared_run.turn);
            Arc::from(match &*last_run.borrow() {
                None => "not run · press Run compiled circuit".to_owned(),
                Some((digest, lines)) if stale(&shared_run, digest) => {
                    format!("{} · stale for the present design", lines.join("; "))
                }
                Some((_, lines)) => lines.join("; "),
            })
        });
    }
    {
        // Every rating check the project keeps, read from the project itself, so a reopened
        // project shows each one; a check of another design is said stale.
        let shared = shared.clone();
        crate::driver::ailuros_project::value(w, body, "Rating checks", move |w| {
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            let now = Sheet::of(&session).map(|s| s.digest).ok();
            Arc::from(match super::compiled::kept_limits(&session) {
                Err(why) => format!("unreadable · {why}"),
                Ok(kept) if kept.is_empty() => format!(
                    "none kept · type Limit part, Limit watts and Limit for, then press Run \
                     compiled circuit · {}",
                    super::compiled::RATING_CAVEAT
                ),
                Ok(kept) => kept
                    .iter()
                    .map(|k| {
                        if now.as_deref() != Some(k.digest.as_str()) {
                            format!("{} · stale for the present design", k.line())
                        } else {
                            k.line()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            })
        });
    }
    super::study::values(w, body, &shared, &studied);
    super::instruments::values(w, body, &shared, &instruments);
    super::trial::values(w, body, &shared, &instruments);
    look::status(w, body, "Experiment notice", move |w| w.get(notice));
    body
}

/// Start a recipe on the typed terminal, or on the selected sheet pin when nothing is typed, and
/// stage it.
pub fn new_experiment(
    session: &mut Session,
    typed: &str,
    selection: Option<&ObjectRef>,
) -> Result<(String, String), String> {
    let sheet = Sheet::of(session)?;
    let observed = if typed.trim().is_empty() {
        selection.and_then(|object| sheet.selected(object)).ok_or(
            "select a terminal on the sheet, or type one such as J1.2, before New experiment",
        )?
    } else {
        sheet.resolve(typed)?
    };
    let id = fresh_id(session, &sheet, &observed);
    let setup = Setup::new(&id, &sheet, observed);
    save(session, &setup)?;
    let said = format!(
        "experiment {id} on {} · saved as {} · choose a reference, add a virtual source and a meter",
        sheet.display(&setup.observed),
        recipe_path(&id)
    );
    Ok((id, said))
}

/// Change the open recipe and stage it again.
fn edit(
    shared: &Rc<Shared>,
    current: &Rc<RefCell<Option<String>>>,
    change: impl FnOnce(&mut Setup, &Sheet) -> Result<String, String>,
) -> Result<String, String> {
    let id = current
        .borrow()
        .clone()
        .ok_or("press New experiment on a terminal first")?;
    let mut session = shared.session.borrow_mut();
    let mut setup = open(&session, &id)?;
    let sheet = Sheet::of(&session)?;
    let said = change(&mut setup, &sheet)?;
    save(&mut session, &setup)?;
    Ok(said)
}

/// The native runs one view started: which may still be kept, and whether one is going.
///
/// `Cancel run` moves the serial on, so a run that answers afterwards is read and dropped; so is
/// one a newer run replaced. A dropped run adds no trace and leaves the earlier ones as they were.
#[derive(Default)]
pub struct NativeRuns {
    serial: Cell<u64>,
    going: Cell<bool>,
}

impl NativeRuns {
    /// A run starts: its serial.
    pub fn begin(&self) -> u64 {
        let next = self.serial.get().wrapping_add(1);
        self.serial.set(next);
        self.going.set(true);
        next
    }

    /// Stop the run going. Whether one was.
    pub fn cancel(&self) -> bool {
        let was = self.going.replace(false);
        if was {
            self.serial.set(self.serial.get().wrapping_add(1));
        }
        was
    }

    /// Whether the run started as `serial` may be kept now; it is then no longer going.
    pub fn lands(&self, serial: u64) -> bool {
        let keeps = self.going.get() && self.serial.get() == serial;
        if keeps {
            self.going.set(false);
        }
        keeps
    }
}

/// How long a held run waits before it goes on regardless.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

/// A native run held at its start, an injected delay outside the edit path: a driven case emits
/// `ailuros-hold-run` so a run is still going when it presses `Cancel run`, and
/// `ailuros-release-run` to let it go — the events the bench's runs answer too. A held run solves
/// exactly what it would have, only later.
#[derive(Default)]
struct Gate {
    released: Mutex<bool>,
    wake: Condvar,
}

impl Gate {
    fn wait(&self) {
        let guard = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = self
            .wake
            .wait_timeout_while(guard, HOLD_LIMIT, |released| !*released);
    }

    fn release(&self) {
        *self.released.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }
}

/// The hold a case armed, if any, for runs starting now.
#[derive(Default)]
struct Held {
    gate: RefCell<Option<Arc<Gate>>>,
}

/// The World's hold, listening for the case's two events from the first view on.
fn held(w: &mut World) -> Rc<Held> {
    if let Some(held) = w.ext::<Held>() {
        return held;
    }
    let held = Rc::new(Held::default());
    w.set_ext(held.clone());
    let hold = w.rt.event_name("ailuros-hold-run");
    let release = w.rt.event_name("ailuros-release-run");
    let root = w.rt.root();
    w.within(root, |w| {
        w.listen(hold, |w, _| {
            if let Some(held) = w.ext::<Held>() {
                held.gate.borrow_mut().get_or_insert_with(Default::default);
            }
        });
        w.listen(release, |w, _| {
            if let Some(held) = w.ext::<Held>()
                && let Some(gate) = held.gate.borrow_mut().take()
            {
                gate.release();
            }
        });
    });
    held
}

/// What `Change part value` showed before it commits: the part, the text typed and the draft it
/// was read against.
type ShownValue = (String, String, lince_ailuros_project::Generation);

/// A value typed in the Lince value field, with its unit, and the sheet `Value` text it is written
/// as: the convention of the bench's `Component value`.
///
/// The field's convention is SI: `1 MΩ` is one megohm, `1 mΩ` one milliohm, and the unit is
/// required. The sheet's `Value` is a different dialect, the one [`super::circuit::value`] reads
/// (`2k`, `4.7u`, no unit), so the written text is chosen and then read back with that reader: it
/// is kept only when it reads as the same number, and otherwise the plain decimal is written.
/// Neither convention is ever read as the other.
pub(super) fn sheet_value(text: &str, unit: &str) -> Result<(f64, String), String> {
    let q = lince_ailuros_project::bench::parse_quantity(text).map_err(|e| e.to_string())?;
    if q.unit != unit {
        return Err(format!("{text} is in {}, not {unit}", q.unit));
    }
    if !q.value.is_finite() || (unit != "V" && q.value <= 0.) {
        return Err(format!("{text} is not a positive value in {unit}"));
    }
    let reads_back =
        |written: &str| super::circuit::value(written) == Some(q.value);
    let scaled = engineering(q.value);
    let written = if reads_back(&scaled) {
        scaled
    } else {
        format!("{}", q.value)
    };
    if !reads_back(&written) {
        return Err(format!(
            "{text} has no sheet Value that reads back as {}",
            q.value
        ));
    }
    Ok((q.value, written))
}

/// `value` with the scale letter of [`super::circuit::value`]: `2000` is `2k`, `4.7e-6` is
/// `4.7u`. The digits are moved as text, from the shortest decimal that reads back as `value`,
/// so no division adds a rounding of its own.
fn engineering(value: f64) -> String {
    if value == 0. {
        return "0".to_owned();
    }
    let sci = format!("{:e}", value.abs());
    let Some((digits, exponent)) = sci.split_once('e') else {
        return format!("{value}");
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return format!("{value}");
    };
    let scaled = (exponent.div_euclid(3) * 3).clamp(-12, 12);
    let letter = match scaled {
        12 => "T",
        9 => "G",
        6 => "M",
        3 => "k",
        0 => "",
        -3 => "m",
        -6 => "u",
        -9 => "n",
        _ => "p",
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{fraction}");
    // Where the decimal point falls in `all` once the exponent is the scaled one.
    let point = whole.len() as i32 + exponent - scaled;
    let mantissa = if point <= 0 {
        format!("0.{}{all}", "0".repeat(point.unsigned_abs() as usize))
    } else {
        let point = point as usize;
        let padded = format!("{all:0<point$}");
        let (int, frac) = padded.split_at(point);
        let frac = frac.trim_end_matches('0');
        if frac.is_empty() {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    };
    let sign = if value < 0. { "-" } else { "" };
    format!("{sign}{mantissa}{letter}")
}

/// One placed part of the project's sheet: its instance path and symbol UUID.
fn placed(sheet: &Sheet, part: &str) -> Result<(String, String), String> {
    let found: Vec<_> = sheet.hierarchy.occurrences()
        .filter(|((path, symbol), o)| o.reference == part || sheet.hierarchy.part(path, symbol) == part)
        .map(|(at, _)| at.clone())
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("{part} is not placed on {}", sheet.path)),
        many => Err(format!(
            "{part} names {} parts of the design; annotate it so each part has its own designator",
            many.len()
        )),
    }
}

/// `text` typed for `part`'s value: the quantity in the part's unit, the unit, and the sheet
/// `Value` it is written as ([`sheet_value`]). A part that states its quantity in `Sim.Params`,
/// or states none this field writes, is refused: writing its `Value` would change nothing the
/// experiment reads.
pub fn typed_part_value(
    session: &Session,
    part: &str,
    text: &str,
) -> Result<(f64, &'static str, String), String> {
    let part = part.trim();
    let sheet = Sheet::of(session)?;
    let (path, uuid) = placed(&sheet, part)?;
    let symbol = sheet
        .hierarchy
        .symbol(&path, &uuid)
        .ok_or_else(|| format!("{part} is not placed on {}", sheet.path))?;
    let field = |key: &str| {
        symbol
            .properties
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.value.trim().to_owned())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                sheet
                    .hierarchy
                    .library(&path, &uuid)
                    .and_then(|l| l.property(key))
                    .map(|p| p.value.trim().to_owned())
                    .filter(|v| !v.is_empty())
            })
    };
    let (unit, key) = match field("Sim.Device").map(|d| d.to_ascii_uppercase()).as_deref() {
        Some("R") => ("Ω", "r"),
        Some("C") => ("F", "c"),
        Some("L") => ("H", "l"),
        Some("V") => ("V", "dc"),
        Some("I") => ("A", "dc"),
        Some(other) => {
            return Err(format!(
                "{part} is a Sim.Device {other}; its value is not one quantity this field writes"
            ));
        }
        None => match super::circuit::device(&symbol.lib_id) {
            Some(Device::Resistor) => ("Ω", "r"),
            Some(Device::Capacitor) => ("F", "c"),
            Some(Device::Inductor) => ("H", "l"),
            Some(Device::Voltage) => ("V", "dc"),
            Some(Device::Terminals) | None => {
                return Err(format!(
                    "{part} ({}) states no value the experiment reads",
                    symbol.lib_id
                ));
            }
        },
    };
    let in_params = field("Sim.Params").is_some_and(|params| {
        params
            .split_whitespace()
            .any(|pair| pair.split_once('=').is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)))
    });
    if in_params {
        return Err(format!(
            "{part} states its value in Sim.Params {key}=, which this field does not write"
        ));
    }
    let (quantity, written) = sheet_value(text, unit).map_err(|why| format!("{part}: {why}"))?;
    Ok((quantity, unit, written))
}

/// The `Value` `part` states on the project's sheet now, and what the sheet dialect reads it as.
fn written_value(session: &Session, part: &str) -> Option<(String, f64)> {
    let sheet = Sheet::of(session).ok()?;
    let (path, uuid) = placed(&sheet, part).ok()?;
    let text = sheet.hierarchy.symbol(&path, &uuid)?.value.trim().to_owned();
    let read = super::circuit::value(&text)?;
    Some((text, read))
}

/// The edit that sets `part`'s value on the project's sheet, as one typed KiCad change through the
/// session. A value the experiment could not read is refused before anything is written.
pub fn part_value_edit(session: &Session, part: &str, value: &str) -> Result<Edit, String> {
    let (part, value) = (part.trim(), value.trim());
    if super::circuit::value(value).is_none() {
        return Err(format!(
            "{value:?} is not a value the experiment reads; write it as 2k or 2.2k"
        ));
    }
    part_property_edit(session, part, "Value", value)
}

/// The edit that sets the property `key` of `part` on the project's sheet to `text`, as one
/// typed KiCad change through the session. The part is one placed symbol of a sheet the design
/// places once.
pub fn part_property_edit(
    session: &Session,
    part: &str,
    key: &str,
    text: &str,
) -> Result<Edit, String> {
    let part = part.trim();
    let sheet = Sheet::of(session)?;
    let (path, uuid) = placed(&sheet, part)?;
    let drawn = sheet
        .hierarchy
        .occurrence(&path, &uuid)
        .map(|o| o.file.clone())
        .ok_or_else(|| format!("{part} is not placed on {}", sheet.path))?;
    // A sheet placed more than once draws its parts once: their Value is every placement's.
    let placements = sheet.hierarchy.placements(&drawn);
    if placements > 1 {
        return Err(format!(
            "{} is drawn on {drawn}, which the design places {placements} times, so its value is \
             every placement's; write it as a parameter such as ${{R}} and give each placement \
             its own",
            sheet.hierarchy.part(&path, &uuid)
        ));
    }
    let package = sheet.hierarchy.package(&drawn);
    let file = package
        .strip_prefix("electronics/")
        .ok_or_else(|| format!("{package} is not a sheet of the project's electronics"))?;
    Ok(Edit::Sheet(KicadEdit {
        file: file.to_owned(),
        target: Target::SymbolProperty {
            uuid,
            key: key.to_owned(),
        },
        change: Change::SetProperty {
            value: text.to_owned(),
        },
    }))
}

/// Tell every view of the session, then say what happened. The session is not borrowed here, so
/// a label that reads it again cannot collide with the edit.
pub(super) fn finish(
    w: &mut World,
    shared: &Rc<Shared>,
    notice: Signal<Arc<str>>,
    said: Result<String, String>,
) {
    shared.changed(w);
    let text = match said {
        Ok(text) => text,
        Err(why) => format!("refused · {why}"),
    };
    w.set(notice, Arc::from(text));
}

/// A typed value in `unit`, parsed as the Lince value field reads it.
pub(super) fn quantity(text: &str, unit: &str) -> Result<f64, String> {
    let q = lince_ailuros_project::bench::parse_quantity(text).map_err(|e| e.to_string())?;
    if q.unit != unit {
        return Err(format!("{text} is in {}, not {unit}", q.unit));
    }
    Ok(q.value)
}

/// The Inspector follows the trace that landed, including when the solver reused it.
fn adopt_reading(shared: &Shared, id: &str, t: &Trace) -> Result<(), String> {
    use crate::driver::ailuros_project::operating::Prediction;
    let mut reading = shared.work.reading.borrow_mut();
    *reading = None;
    *reading = Some(Prediction::capture(&shared.session.borrow(), id, t)?);
    Ok(())
}

/// The open recipe in one line.
fn describe(shared: &Rc<Shared>, current: &Rc<RefCell<Option<String>>>) -> String {
    let Some(id) = current.borrow().clone() else {
        return "no experiment yet · select a sheet terminal and press New experiment".to_owned();
    };
    let session = shared.session.borrow();
    let (setup, sheet) = match (open(&session, &id), Sheet::of(&session)) {
        (Ok(setup), Ok(sheet)) => (setup, sheet),
        (Err(why), _) | (_, Err(why)) => return why,
    };
    format!(
        "{id} · {} · observe {} · reference {} · source {} · meter {}",
        setup.sheet,
        sheet.display(&setup.observed),
        setup
            .reference
            .as_ref()
            .map_or_else(|| "not chosen".to_owned(), |t| sheet.display(t)),
        setup.source.as_ref().map_or_else(
            || "none".to_owned(),
            |s| format!("{} V at {}", s.volts, sheet.display(&s.plus))
        ),
        match &setup.meter {
            None => "none".to_owned(),
            Some(MeterSpec { load_ohms: None }) => "ideal".to_owned(),
            Some(MeterSpec {
                load_ohms: Some(ohms),
            }) => format!("{ohms} Ω input resistance"),
        }
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::jobs::NoJobs;
    use lince_ailuros_project::objects::Discipline;
    use lince_ailuros_project::power::Segment;
    use lince_ailuros_project::power::saved::SavedPath;
    use lince_ailuros_project::session::{Expectation, SaveOutcome};
    use lince_ailuros_project::{ProjectId, RevisionId};

    /// The divider the plan publishes: a project a builder opens, not a fixture this module owns.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );

    /// J1's UUID in that archive's `electronics/divider.kicad_sch`.
    const J1: &str = "9a510d2b-744a-40a6-aaeb-000000000002";

    fn opened(path: &std::path::Path) -> Session {
        let mut archive = Archive::open_path(path).expect("the archive opens");
        Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0
    }

    /// The selection a builder makes by clicking J1.2 on the sheet.
    fn j1_2(session: &Session) -> ObjectRef {
        ObjectRef::new(
            session.project().clone(),
            Vec::new(),
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: "/".to_owned(),
                symbol: J1.to_owned(),
                pin: "2".to_owned(),
            },
        )
        .expect("a sheet pin reference")
    }

    /// Hand calculation for the 13 table: R1 above, R2 below the observed node, the meter in
    /// parallel with R2 and `series` ohms of path resistance in the source's loop.
    fn by_hand(volts: f64, load: Option<f64>, series: f64) -> (f64, f64) {
        let (upper, lower) = (1000., 1000.);
        let lower = match load {
            Some(l) => lower * l / (lower + l),
            None => lower,
        };
        let amps = volts / (upper + lower + series);
        (amps * lower, -amps)
    }

    fn close(found: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (found - expected).abs() <= tolerance,
            "{what}: {found} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn a_connector_port_survives_a_load_with_the_same_pin_name() {
        let session = opened(std::path::Path::new(ARCHIVE));
        let sheet = Sheet::of(&session).expect("divider");
        let pin = |text| sheet.resolve(text).unwrap();
        let vin = pin("J1.1");
        assert_eq!(sheet.choose_pin("VIN", vec![pin("R1.1"), vin.clone()]), Ok(vin.clone()));
        assert!(sheet.choose_pin("VIN", vec![pin("R1.1"), pin("R2.1")]).is_err());
        assert!(sheet.choose_pin("VIN", vec![vin, pin("J1.2")]).is_err());
    }

    /// Attachments track the recipe and its selected supply path across edits.
    #[test]
    fn operating_point_keeps_its_pin_and_only_the_geometry_it_read() {
        use crate::driver::ailuros_project::operating::{Prediction, attached};

        let mut session = opened(std::path::Path::new(ARCHIVE));
        let pin = j1_2(&session);
        let (id, _) = new_experiment(&mut session, "", Some(&pin)).unwrap();
        let sheet = Sheet::of(&session).unwrap();
        let mut setup = open(&session, &id).unwrap();
        setup.reference = Some(sheet.resolve("RET").unwrap());
        setup.source = Some(SourceSpec { plus: sheet.resolve("VIN").unwrap(), volts: 5. });
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).unwrap();
        let ideal = run_native(&mut session, &id).unwrap();
        let reading = Prediction::capture(&session, &id, &ideal).unwrap();
        let mut wrong = pin.clone();
        if let ObjectKey::SheetPin { pin, .. } = &mut wrong.key {
            *pin = "1".into();
        }
        assert!(reading.attach(&mut session, &wrong).is_err());
        assert_eq!(attached(&session), "no operating point attached");
        reading.attach(&mut session, &pin).unwrap();
        assert!(attached(&session).contains("J1.2 (SENSE) reads 2.500000 V"));

        // Change a cutout, then copper. The ideal sheet solve reads neither.
        let cutout = |s: &mut Session, mm: u32| {
            s.stage_source(
                "mechanical/panel.json",
                format!(r#"{{"cutout_mm":{mm}}}"#).into_bytes(),
                Role::Source,
            ).unwrap();
        };
        cutout(&mut session, 9);
        assert!(attached(&session).contains("current after a purely mechanical edit"));
        let board = "electronics/path.kicad_pcb";
        let copper = |s: &mut Session, end: u32| {
            s.stage_source(
                board,
                format!(r#"(kicad_pcb (version 20240108)
                    (segment (start 1 1) (end {end} 1) (width 0.2) (layer "F.Cu") (net 1)))"#)
                    .into_bytes(),
                Role::Source,
            ).unwrap();
        };
        copper(&mut session, 10);
        assert!(attached(&session).contains("current after a board geometry edit"));

        // Now 12 derives the selected path from this board. A real path segment
        // on each lead affects the native solve. A retrace or stale extraction
        // cannot be certified by choosing Attach again.
        let at = |hole: &str| ObjectRef::new(
            pin.project.clone(),
            Vec::new(),
            Discipline::Bench,
            ObjectKey::Contact { hole: hole.to_owned() },
        ).unwrap();
        let path = saved::path("R2").unwrap();
        let keep = |s: &mut Session, resistance| {
            let mut graph = PathGraph::new(5.);
            graph.push_supply(Segment::measured(at("A1"), RevisionId("r1".into()), resistance));
            graph.push_return(Segment::measured(at("A3"), RevisionId("r1".into()), 0.1));
            let bytes = SavedPath::of("R2", &at("A2"), &graph).unwrap().bytes().unwrap();
            s.stage_derived(&path, bytes, vec![board.to_owned()], saved::PRODUCER.to_owned()).unwrap();
        };
        keep(&mut session, 0.1);
        setup.parasitics = Some(select_parasitics(&session, "R2").unwrap());
        save(&mut session, &setup).unwrap();
        assert!(reading.attach(&mut session, &pin).is_err());
        let solved = run_native(&mut session, &id).unwrap();
        close(solved.volts, 5000. / 2000.2, 1e-6, "the actual path drops voltage");
        let physical = Prediction::capture(&session, &id, &solved).unwrap();
        physical.attach(&mut session, &pin).unwrap();
        assert!(attached(&session).contains("current: nothing it read has changed"));
        cutout(&mut session, 12);
        assert!(attached(&session).contains("current after a purely mechanical edit"));
        keep(&mut session, 0.3);
        assert!(attached(&session).contains("needs a new run"));
        assert!(physical.attach(&mut session, &pin).is_err());
        keep(&mut session, 0.1);
        assert!(attached(&session).contains("current after a purely mechanical edit"));
        copper(&mut session, 20);
        assert!(session.require_current(&path).is_err());
        assert!(select_parasitics(&session, "R2").is_err());
        assert!(attached(&session).contains("needs a new run"));
        // Re-extract the same resistance over the edited board. Re-selecting
        // its measured value alone cannot validate the previous solve.
        keep(&mut session, 0.1);
        assert!(select_parasitics(&session, "R2").is_ok());
        assert!(attached(&session).contains("needs a new run"));
        assert!(physical.attach(&mut session, &pin).is_err());
    }

    /// The builder's route on the published divider: select J1.2, New experiment, RET as the
    /// reference, a 5 V virtual source on VIN, an ideal meter, a 1 kΩ meter, compare, select a
    /// path from 12, offer the reference run with no worker, save and reopen.
    #[test]
    fn ailuros_project_round_trip() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let contacts = session.bytes_of("bench/contacts.csv").expect("original map").to_vec();
        let sheet_bytes = session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the published sheet")
            .to_vec();

        // New experiment on the selected terminal.
        let selection = j1_2(&session);
        let (id, _) =
            new_experiment(&mut session, "", Some(&selection)).expect("an experiment on J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = open(&session, &id).expect("the recipe is staged");
        assert_eq!(sheet.display(&setup.observed), "J1.2 (SENSE)");

        // Nothing runs before the reference, the source and the meter are chosen.
        assert!(setup.run(&sheet, 1).is_err(), "no reference yet");

        // RET by net name resolves to the connector's own pin.
        let ret = sheet.resolve("RET").expect("RET is a net of the sheet");
        assert_eq!(sheet.display(&ret), "J1.3 (RET)");
        setup.reference = Some(ret);
        let vin = sheet.resolve("VIN").expect("VIN is a net");
        setup.source = Some(SourceSpec {
            plus: vin.clone(),
            volts: 5.,
        });
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).expect("the recipe stages");

        // A reference on the observed net, or a source on the reference, is refused.
        let mut wrong = setup.clone();
        wrong.source = Some(SourceSpec {
            plus: sheet.resolve("J1.3").expect("J1.3"),
            volts: 5.,
        });
        assert!(wrong.run(&sheet, 1).is_err(), "a source shorted by the reference");

        // Ideal wires: two resistors, the source, no load, no parasitic.
        let circuit = setup.instrumented(&sheet).expect("it instruments");
        assert_eq!(circuit.solved().len(), 3, "R1, R2 and the source only");

        let ideal = run_native(&mut session, &id).expect("the native solver runs");
        let (v, i) = by_hand(5., None, 0.);
        close(ideal.volts, v, VOLT_TOLERANCE, "ideal SENSE");
        close(ideal.volts, 2.5, VOLT_TOLERANCE, "the 13 table's 2.500000 V");
        close(ideal.source_amps, i, AMP_TOLERANCE, "ideal source current");
        close(ideal.source_amps, -2.5e-3, AMP_TOLERANCE, "the 13 table's −2.5 mA");

        // Vary the probe loading: a 1 kΩ meter.
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        let loaded = run_native(&mut session, &id).expect("the loaded run");
        close(loaded.volts, 5. / 3., VOLT_TOLERANCE, "the 13 table's 5/3 V");
        close(loaded.source_amps, -10e-3 / 3., AMP_TOLERANCE, "the 13 table's −10/3 mA");
        let loaded_circuit = setup.instrumented(&sheet).expect("it instruments");
        assert_eq!(
            loaded_circuit.solved().len(),
            4,
            "the meter's load is one element, present once"
        );
        assert_eq!(
            loaded_circuit.circuit.elements.len(),
            3,
            "the load belongs to the meter's probe, not to the circuit revision"
        );

        // Compare traces: both current, the loaded one against the ideal one.
        let kept = traces(&session, &id).expect("the traces read back");
        assert_eq!(kept.len(), 2);
        let rows = compare(&kept, &sheet.digest, &setup.conditions());
        assert!(rows.iter().all(|r| r.ends_with("current")), "{rows:?}");
        assert!(
            rows[1].contains(&format!("{:+.6} V", 5. / 3. - 2.5)),
            "the meter's own effect is shown: {rows:?}"
        );

        // A path selected from 12: 0.1 Ω out and 0.1 Ω back, each its own element.
        let at = |hole: &str| {
            ObjectRef::new(
                ProjectId("ailuros-divider".to_owned()),
                Vec::new(),
                Discipline::Bench,
                ObjectKey::Contact {
                    hole: hole.to_owned(),
                },
            )
            .expect("a contact reference")
        };
        let mut path = PathGraph::new(5.);
        path.push_supply(Segment::measured(at("A1"), RevisionId("r1".to_owned()), 0.1));
        path.push_return(Segment::measured(at("A3"), RevisionId("r1".to_owned()), 0.1));
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).expect("the recipe stages");
        // Nothing kept by 12 yet: Include parasitics has nothing to select, and the recipe stays
        // on ideal wires.
        assert!(select_parasitics(&session, "").is_err());
        assert!(
            parasitics_status(&session, &setup)
                .starts_with("none selected · ideal wires; 12 keeps no traced path"),
            "{}",
            parasitics_status(&session, &setup)
        );
        // 12 keeps R2's closed round trip as a derived member, as Trace supply and return does;
        // Include parasitics selects it by its load, exactly as the button does.
        let keep = |session: &mut Session, path: &PathGraph| {
            let bytes = SavedPath::of("R2", &at("A2"), path)
                .and_then(|kept| kept.bytes())
                .expect("a closed round trip");
            session
                .stage_derived(
                    &saved::path("R2").expect("a load name"),
                    bytes,
                    vec!["electronics/divider.kicad_sch".to_owned()],
                    saved::PRODUCER.to_owned(),
                )
                .expect("12 keeps it");
        };
        keep(&mut session, &path);
        assert_eq!(traced_names(&session), vec!["R2".to_owned()]);
        assert!(
            select_parasitics(&session, "R9").is_err(),
            "a path 12 does not keep"
        );
        setup.parasitics = Some(select_parasitics(&session, "R2").expect("the kept path"));
        assert_eq!(
            setup.parasitics.as_ref().map(|p| p.path.as_str()),
            Some("bench/paths/R2.trace.json")
        );
        assert_eq!(
            select_parasitics(&session, ""),
            select_parasitics(&session, "bench/paths/R2.trace.json"),
            "the only kept path, by name or by package path"
        );
        save(&mut session, &setup).expect("the recipe stages");
        assert!(
            parasitics_status(&session, &setup)
                .starts_with("selected from 12 · bench/paths/R2.trace.json · 1 supply segment(s)"),
            "{}",
            parasitics_status(&session, &setup)
        );
        assert_eq!(
            setup.instrumented(&sheet).expect("it instruments").solved().len(),
            5,
            "each selected segment is one element"
        );
        let lossy = run_native(&mut session, &id).expect("the run with parasitics");
        let (v, i) = by_hand(5., None, 0.2);
        // 0.2 Ω moves SENSE by 0.25 mV and the current by 0.25 µA: both tolerances are far
        // tighter, so a run that ignored the selected path would fail here.
        close(lossy.volts, v, 1e-6, "SENSE with 0.2 Ω of path");
        close(lossy.source_amps, i, 1e-9, "source current with 0.2 Ω of path");
        assert!(lossy.volts < ideal.volts, "the path drops some volts");
        // The earlier traces asked another question: they stay, marked stale.
        let kept = traces(&session, &id).expect("the traces read back");
        let rows = compare(&kept, &sheet.digest, &setup.conditions());
        assert_eq!(rows.len(), 3);
        assert!(rows[0].ends_with("kept with its own") && rows[2].ends_with("current"));
        // One named value per signal: each trace's volts, then its source's milliamperes.
        let named = signals(&kept, &sheet.digest, &setup.conditions());
        assert_eq!(named.len(), 6);
        assert!(named[4].starts_with(&format!("{:.6} V at {} · run ", kept[2].volts, kept[2].observed)), "{}", named[4]);
        assert!(named[5].contains(" mA drawn from source ") && named[5].contains(" · run "), "{}", named[5]);
        // A path with no return is refused.
        let mut open_path = path.clone();
        open_path.open_return();
        assert!(Parasitics::from_path("open", &open_path).is_err());
        // 12 traces R2 again with a worse supply lead: the selected path is said to be old, and
        // the recipe keeps the one it selected until the builder includes the new one.
        let mut retraced = PathGraph::new(5.);
        retraced.push_supply(Segment::measured(at("A1"), RevisionId("r2".to_owned()), 0.3));
        retraced.push_return(Segment::measured(at("A3"), RevisionId("r1".to_owned()), 0.1));
        keep(&mut session, &retraced);
        assert!(
            parasitics_status(&session, &setup).contains("12 has traced it again since"),
            "{}",
            parasitics_status(&session, &setup)
        );
        assert_eq!(
            open(&session, &id).expect("the recipe").parasitics,
            setup.parasitics
        );

        // The reference run with no worker: its own availability and an unverified result, and
        // the native traces exactly as they were.
        let before = traces(&session, &id).expect("the traces");
        assert!(reference_availability(&NoJobs).starts_with("unavailable"));
        let offered = offer_reference(&mut session, &id, &NoJobs).expect("it is offered");
        assert!(
            matches!(offered, ReferenceResult::Unverified { .. }),
            "{offered:?}"
        );
        assert_eq!(traces(&session, &id).expect("the traces"), before);
        let (deck, vectors) = setup.reference_deck(&sheet).expect("a deck");
        // Five cards (R1, R2, two path segments, the source) and only the commands written here.
        assert_eq!(
            deck.lines()
                .filter(|l| l.starts_with('R') || l.starts_with('V'))
                .count(),
            5,
            "{deck}"
        );
        assert!(
            deck.ends_with(&format!(
                ".control\nop\nprint {} {}\nquit\n.endc\n.end\n",
                vectors[0], vectors[1]
            )),
            "{deck}"
        );
        // A reply printing the hand values agrees; one off by 2 mV disagrees.
        let reply = |volts: f64| Outcome::Completed {
            outputs: BTreeMap::from([(
                "print.txt".to_owned(),
                format!("{} = {volts:e}\n{} = {:e}\n", vectors[0], vectors[1], i).into_bytes(),
            )]),
            diagnostics: Vec::new(),
            tool: None,
        };
        assert!(matches!(
            land(&reply(v), &vectors, &lossy),
            ReferenceResult::Agrees { .. }
        ));
        assert!(matches!(
            land(&reply(v + 2e-3), &vectors, &lossy),
            ReferenceResult::Disagrees { .. }
        ));
        assert!(matches!(
            land(&Outcome::Cancelled, &vectors, &lossy),
            ReferenceResult::Unverified { .. }
        ));

        // The sheet was never edited by any of it.
        assert_eq!(
            session.bytes_of("electronics/divider.kicad_sch"),
            Some(sheet_bytes.as_slice())
        );

        // Save, reopen: the recipe and every trace come back.
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let to = scratch.path().join("Divider.ailuros");
        let outcome = session
            .save_revision(&to, Expectation::absent())
            .expect("the save runs");
        assert!(
            matches!(outcome, SaveOutcome::Saved { .. } | SaveOutcome::Blocked { receipt: Some(_), .. }),
            "{outcome:?}"
        );
        let independent = crate::driver::archive::read(&std::fs::read(&to).unwrap()).unwrap();
        assert_eq!(independent.members["bench/contacts.csv"], contacts);
        assert_eq!(independent.members["electronics/divider.kicad_sch"], sheet_bytes);

        let reopened = opened(&to);
        let circuit = crate::driver::ailuros_project::circuit::bind(&reopened).unwrap();
        let mut groups: Vec<_> = circuit.sheet.intended().iter()
            .map(|pins| {
                let mut names = circuit.names(pins);
                names.sort();
                names.join(",")
            }).collect();
        groups.sort();
        assert_eq!(groups, ["J1.1,R1.1", "J1.2,R1.2,R2.1", "J1.3,R2.2"]);
        assert_eq!(reopened.bytes_of("bench/contacts.csv"), Some(contacts.as_slice()));
        assert_eq!(open(&reopened, &id).expect("the recipe reopens"), setup);
        assert_eq!(
            traces(&reopened, &id).expect("the traces reopen"),
            traces(&session, &id).expect("the traces")
        );
        assert_eq!(experiments(&reopened), vec![id]);
    }

    /// A terminal that names nothing, an ambiguous or missing net and a missing reference are
    /// refused with the builder's own words.
    #[test]
    fn new_experiment_refuses_what_the_sheet_does_not_have() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let sheet = Sheet::of(&session).expect("the root sheet");
        assert!(sheet.resolve("J1.9").is_err());
        assert!(sheet.resolve("NOWHERE").is_err());
        assert!(new_experiment(&mut session, "", None).is_err());
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let (again, _) = new_experiment(&mut session, "J1.2", None).expect("a second one");
        assert_ne!(id, again, "a new experiment never overwrites another");
        let setup = open(&session, &id).expect("the recipe");
        assert!(setup.instrumented(&sheet).is_err(), "nothing chosen yet");
    }

    /// Ailuros 13 box 2 on the published divider: the selected sheet builds one
    /// `lince-network-instruments` experiment, the observed terminal maps to its node and back,
    /// the same parts reach `lince-mixed-signal`, and the recipe, the traces and the two generated
    /// decks are four separate members with their own roles.
    #[test]
    fn selected_sheet_builds_one_experiment_for_both_solvers() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");

        let circuit = setup.instrumented(&sheet).expect("it instruments");
        // The experiment is on exactly this revision, with the meter and the source current.
        assert_eq!(circuit.experiment.circuit, circuit.circuit.id());
        assert_eq!(circuit.experiment.probes.len(), 2);
        assert!(circuit.experiment.check(&circuit.circuit).is_ok());
        assert_eq!(circuit.experiment.model_choices.len(), 2, "R1 and R2");
        // The observed terminal to its node and back.
        assert_eq!(circuit.map.node_of(&setup.observed), Some(circuit.observed));
        assert!(circuit.map.terminals_on(circuit.observed).contains(&setup.observed));
        assert!(circuit.map.terminals_on(0).contains(setup.reference.as_ref().expect("RET")));
        // The same two parts, read back by lince-mixed-signal.
        let Fed::Same(feed) = &circuit.fed else {
            panic!("the divider's parts are passive: {:?}", circuit.fed);
        };
        assert_eq!(feed.text.lines().filter(|l| l.starts_with('R')).count(), 2);
        assert!(circuit.warnings.is_empty(), "{:?}", circuit.warnings);

        // A run: the experiment through the solver, 5/3 V under a 1 kΩ meter.
        let recipe_before = session.bytes_of(&recipe_path(&id)).expect("recipe").to_vec();
        let trace = run_native(&mut session, &id).expect("it runs");
        close(trace.volts, 5. / 3., VOLT_TOLERANCE, "SENSE under a 1 kΩ meter");
        close(trace.source_amps, -10e-3 / 3., AMP_TOLERANCE, "the source current");
        assert!(trace.mixed_signal.starts_with("fed 2 part(s)"), "{}", trace.mixed_signal);
        assert_eq!(trace.experiment.len(), 16);
        offer_reference(&mut session, &id, &NoJobs).expect("it is offered");

        // Four members, each with its own role: the recipe is untouched by the run.
        assert_eq!(
            session.bytes_of(&recipe_path(&id)),
            Some(recipe_before.as_slice()),
            "running never rewrites the recipe"
        );
        let role = |path: &str| session.sources().get(path).map(|staged| staged.role);
        assert_eq!(role(&recipe_path(&id)), Some(Role::Source));
        assert_eq!(role(&traces_path(&id)), Some(Role::Derived));
        assert_eq!(role(&passive_path(&id)), Some(Role::Derived));
        assert_eq!(
            session.bytes_of(&passive_path(&id)),
            Some(feed.text.as_bytes()),
            "the staged feed is the one read back"
        );
        assert_eq!(role(&deck_path(&id)), Some(Role::Derived));
        let staged = session.sources().get(&deck_path(&id)).expect("the deck");
        assert_eq!(staged.inputs, vec![recipe_path(&id), sheet.path.clone()]);

        // The reference deck names the observed node by its terminal, so its vector reads back.
        let (_, vectors) = setup.reference_deck(&sheet).expect("a deck");
        assert!(
            vectors[0].starts_with(&format!("v(n{}_j1_2", circuit.observed)),
            "{vectors:?}"
        );

        // The checked circuit is said in the Castle's words.
        let line = checked_line(&session, &id);
        assert!(line.contains("J1.3 (RET)") && line.contains("lince-mixed-signal · fed"), "{line}");
    }

    /// A runner that reports `job.ngspice` available and keeps what it was asked, standing in
    /// for the confined worker so the reply's path into the project can be driven here.
    #[derive(Default)]
    pub(in crate::driver::experiment) struct Asking {
        pub(in crate::driver::experiment) asked: RefCell<Vec<JobSpec>>,
    }

    impl Jobs for Asking {
        fn capabilities(&self) -> Vec<lince_ailuros_project::session::Capability> {
            vec![lince_ailuros_project::session::Capability {
                id: JobKind::Ngspice.id(),
                available: true,
                reason: None,
            }]
        }

        fn dispatch(
            &self,
            spec: &JobSpec,
        ) -> Result<lince_ailuros_project::jobs::Running, lince_ailuros_project::Error> {
            self.asked.borrow_mut().push(spec.clone());
            Ok(lince_ailuros_project::jobs::Running {
                id: self.asked.borrow().len() as u64,
                kind: spec.kind,
                read_digest: spec.read_digest(),
            })
        }

        fn cancel(
            &self,
            _running: &lince_ailuros_project::jobs::Running,
        ) -> Result<(), lince_ailuros_project::Error> {
            Ok(())
        }
    }

    /// The Castle's grant of the native kinds and nothing else: what `Run native solver` is
    /// offered before it starts a run of its own. It dispatches nothing; a native run is solved
    /// here ([`Session::start_local`]).
    pub(in crate::driver::experiment) struct Native;

    impl Jobs for Native {
        fn capabilities(&self) -> Vec<lince_ailuros_project::session::Capability> {
            [JobKind::NativeDc, JobKind::NativeTransient]
                .into_iter()
                .map(|kind| lince_ailuros_project::session::Capability {
                    id: kind.id(),
                    available: true,
                    reason: None,
                })
                .collect()
        }

        fn dispatch(
            &self,
            _spec: &JobSpec,
        ) -> Result<lince_ailuros_project::jobs::Running, lince_ailuros_project::Error> {
            Err(lince_ailuros_project::Error::Refused(
                "a native run is solved here, never dispatched".to_owned(),
            ))
        }

        fn cancel(
            &self,
            _running: &lince_ailuros_project::jobs::Running,
        ) -> Result<(), lince_ailuros_project::Error> {
            Ok(())
        }
    }

    impl Asking {
        /// The last run dispatched, as the runner answered it.
        pub(in crate::driver::experiment) fn last(
            &self,
        ) -> (lince_ailuros_project::jobs::Running, JobSpec) {
            let asked = self.asked.borrow();
            let spec = asked.last().expect("a run was dispatched").clone();
            let running = lince_ailuros_project::jobs::Running {
                id: asked.len() as u64,
                kind: spec.kind,
                read_digest: spec.read_digest(),
            };
            (running, spec)
        }
    }

    /// The reply the worker gives for `running`: ngspice's `print` block, in the upper case a
    /// deck may write, with the version it ran as.
    fn printed(
        running: lince_ailuros_project::jobs::Running,
        vectors: &[String; 2],
        volts: f64,
        amps: f64,
    ) -> Reply {
        Reply {
            running,
            outcome: Outcome::Completed {
                outputs: BTreeMap::from([(
                    "print.txt".to_owned(),
                    format!(
                        "{} = {volts:e}\n{} = {amps:e}\n",
                        vectors[0].to_ascii_uppercase(),
                        vectors[1].to_ascii_uppercase()
                    )
                    .into_bytes(),
                )]),
                diagnostics: Vec::new(),
                tool: Some(lince_ailuros_project::jobs::Tool {
                    id: "ngspice",
                    version: Some("44.2".to_owned()),
                    provider: Some("file:7".to_owned()),
                    self_tested: true,
                }),
            },
        }
    }

    /// The reference run's reply, delivered into the project: the job carries the deck it froze,
    /// the reply lands against the native run of the same circuit and meter whatever case ngspice
    /// printed in, and the comparison is kept with the solver's version. A revoked worker and an
    /// edited recipe each leave the comparison unverified, never a disagreement.
    #[test]
    fn a_reference_reply_lands_against_its_native_run() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        let native = run_native(&mut session, &id).expect("it runs");
        // By hand: R1 1k over R2 1k ∥ 1k meter, 5 V: 5/3 V and -10/3 mA.
        let (volts, amps) = (5. / 3., -10e-3 / 3.);

        let worker = Asking::default();
        assert!(reference_availability(&worker).starts_with("available"));
        let offered = offer_reference(&mut session, &id, &worker).expect("it is offered");
        let ReferenceResult::Running { deck, asked, .. } = &offered else {
            panic!("dispatched: {offered:?}");
        };
        let (running, spec) = worker.last();
        assert_eq!(spec.expect, vec!["print.txt"], "ngspice.batch's one output");
        assert_eq!(spec.settings["deck_text"].as_str(), Some(deck.as_str()));
        assert_eq!(
            spec.read.get(&deck_path(&id)),
            Some(&sha256_hex(deck.as_bytes())),
            "the deck carried is the deck frozen"
        );

        let reply = printed(running, &asked.vectors, volts, amps);
        let landed = receive(&mut session, &id, asked, reply, &worker);
        let ReferenceResult::Agrees { against, solver, .. } = &landed else {
            panic!("the hand values agree: {landed:?}");
        };
        assert_eq!(*against, native.run);
        assert_eq!(solver, "ngspice 44.2");
        let kept = session
            .sources()
            .get(&reference_result_path(&id))
            .expect("the comparison is kept");
        assert_eq!(kept.role, Role::Derived);
        let text = String::from_utf8(kept.bytes.clone()).expect("text");
        assert!(text.contains("ngspice 44.2"), "{text}");

        // Asked again with nothing changed: the current result is reused, its comparison said
        // again, and the worker is not asked.
        let dispatched = worker.asked.borrow().len();
        let again = offer_reference(&mut session, &id, &worker).expect("offered again");
        let ReferenceResult::Reused { said, .. } = &again else {
            panic!("reused: {again:?}");
        };
        assert!(said.contains("ngspice 44.2 agrees"), "{said}");
        assert!(again.line().starts_with("reused, inputs unchanged · "), "{}", again.line());
        assert_eq!(worker.asked.borrow().len(), dispatched, "nothing was run");

        // A 2 kΩ meter is a new question. By hand: 1k over 1k ∥ 2k, 5 V: 2 V and -3 mA.
        setup.meter = Some(MeterSpec {
            load_ohms: Some(2000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        run_native(&mut session, &id).expect("it runs at 2 kΩ");
        let (volts, amps) = (2., -3e-3);

        // The worker withdrawn before the reply lands: nothing adopted, unverified.
        let offered = offer_reference(&mut session, &id, &worker).expect("offered again");
        let ReferenceResult::Running { asked, .. } = &offered else {
            panic!("dispatched: {offered:?}");
        };
        let revoked = printed(worker.last().0, &asked.vectors, volts, amps);
        assert!(matches!(
            receive(&mut session, &id, asked, revoked, &NoJobs),
            ReferenceResult::Unverified { .. }
        ));

        // Nothing was adopted, so the same question runs again; 2 mV off disagrees.
        let offered = offer_reference(&mut session, &id, &worker).expect("offered again");
        let ReferenceResult::Running { asked, .. } = &offered else {
            panic!("dispatched, the revoked reply adopted nothing: {offered:?}");
        };
        let off = printed(worker.last().0, &asked.vectors, volts + 2e-3, amps);
        assert!(matches!(
            receive(&mut session, &id, asked, off, &worker),
            ReferenceResult::Disagrees { .. }
        ));

        // Back to the 1 kΩ meter, then the recipe edited while it ran: the reply answers
        // another question, is kept superseded for Inspect, and is never compared.
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        let offered = offer_reference(&mut session, &id, &worker).expect("offered again");
        let ReferenceResult::Running { asked, .. } = &offered else {
            panic!("dispatched, the current result answers 2 kΩ: {offered:?}");
        };
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).expect("the recipe stages");
        let late = printed(worker.last().0, &asked.vectors, 5. / 3., -10e-3 / 3.);
        let landed = receive(&mut session, &id, asked, late, &worker);
        let ReferenceResult::Superseded { result } = &landed else {
            panic!("superseded: {landed:?}");
        };
        assert!(landed.line().contains("press Inspect"), "{}", landed.line());
        assert!(
            session.inspect_result(result).is_ok_and(|i| !i.current),
            "kept against its own inputs"
        );
    }

    /// `loaded_probe` (13, "Test `loaded_probe` through the editor…"), on the published divider
    /// and through the same calls the New experiment controls make:
    /// - 2.500 V and 5/3 V, with −2.5 mA and −10/3 mA, within 1 mV and 1 µA, the sheet unchanged;
    /// - R2 changed to 2 kΩ on the sheet (`Change part value`), a new run cancelled and one that
    ///   started before the change refused, so neither adds a trace;
    /// - saved and reopened: the earlier traces are kept and identified as stale for the new R2,
    ///   and a new run answers it — 2.000 V and −3 mA by hand under the 1 kΩ meter;
    /// - the reference comparison with ngspice absent: unverified, every trace as it was.
    ///
    /// The comparison with ngspice present is [`loaded_probe_with_ngspice`].
    #[test]
    fn loaded_probe() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let sheet_path = "electronics/divider.kicad_sch";
        let sheet_bytes = session.bytes_of(sheet_path).expect("the sheet").to_vec();
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).expect("the recipe stages");

        // Each run as `Run native solver` makes it: the native kinds offered, started, solved
        // apart, then landed through the session.
        let runs = NativeRuns::default();
        let started = |session: &mut Session| -> Result<NativeRun, String> {
            session.offer(&Native);
            match start_native(session, &id)? {
                NativeStart::Started(run) => Ok(run),
                NativeStart::Reused { result, .. } => Err(format!("reused {result}")),
            }
        };
        let run = |session: &mut Session| -> Result<Trace, String> {
            let started = started(session)?;
            let serial = runs.begin();
            let results = (started.solver())();
            assert!(runs.lands(serial), "nothing cancelled it");
            match land_native(session, started, results)? {
                NativeLanded::Kept(trace) => Ok(trace),
                NativeLanded::Superseded(result) => Err(format!("superseded {result}")),
            }
        };

        // The ideal probe and the 1 kΩ meter: the 13 table.
        let ideal = run(&mut session).expect("the ideal run");
        close(ideal.volts, 2.5, VOLT_TOLERANCE, "ideal J1.2");
        close(ideal.source_amps, -2.5e-3, AMP_TOLERANCE, "ideal source current");
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        let loaded = run(&mut session).expect("the loaded run");
        close(loaded.volts, 5. / 3., VOLT_TOLERANCE, "J1.2 under a 1 kΩ meter");
        close(loaded.source_amps, -10e-3 / 3., AMP_TOLERANCE, "loaded source current");
        // Its result carries the recipe and sheet it read, and the same inputs reuse it: nothing
        // is solved again and no trace is added.
        session.offer(&Native);
        let NativeStart::Reused { result, trace } =
            start_native(&mut session, &id).expect("asked again")
        else {
            panic!("the same recipe and sheet are not solved again");
        };
        assert_eq!(trace.map(|t| t.run), Some(loaded.run), "the trace it kept");
        let evidence = session.evidence(&result).expect("it carries evidence");
        assert!(evidence.read.contains_key(&recipe_path(&id)), "{:?}", evidence.read);
        assert!(evidence.read.contains_key(sheet_path), "{:?}", evidence.read);
        assert_eq!(traces(&session, &id).expect("the traces").len(), 2);
        assert_eq!(
            session.bytes_of(sheet_path),
            Some(sheet_bytes.as_slice()),
            "no run changed the sheet"
        );

        // Change R2. A value the experiment cannot read, or a part that is not placed, is refused
        // before anything is written.
        assert!(part_value_edit(&session, "R2", "two").is_err());
        assert!(part_value_edit(&session, "R9", "2k").is_err());
        // A run of the same inputs would be reused, so this one asks the ideal probe again — not
        // the current result's question — and the 1 kΩ meter is put back while it runs.
        setup.meter = Some(MeterSpec { load_ohms: None });
        save(&mut session, &setup).expect("the recipe stages");
        let before_edit = started(&mut session).expect("a run started before the edit");
        setup.meter = Some(MeterSpec {
            load_ohms: Some(1000.),
        });
        save(&mut session, &setup).expect("the recipe stages");
        let edit = part_value_edit(&session, "R2", "2k").expect("R2 is on the sheet");
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the edit applies");
        let changed = Sheet::of(&session).expect("the changed sheet");
        assert_ne!(changed.digest, sheet.digest, "R2 is a different sheet now");

        // The run started before the edit answers the old R2: it is kept superseded for Inspect,
        // against its own inputs, and is no trace.
        let results = (before_edit.solver())();
        let NativeLanded::Superseded(late) =
            land_native(&mut session, before_edit, results).expect("it lands")
        else {
            panic!("a run that read the old R2 is superseded");
        };
        assert!(
            session.inspect_result(&late).is_ok_and(|i| !i.current),
            "kept against its own inputs"
        );
        // A new run, cancelled: its claim is released and its reply dropped, so nothing is kept.
        let cancelled = started(&mut session).expect("a new run starts");
        let serial = runs.begin();
        let _dropped = (cancelled.solver())();
        assert!(runs.cancel(), "the run was going");
        assert!(!runs.lands(serial), "a cancelled run is never kept");
        session.stop(cancelled.running()).expect("released");
        assert!(!runs.cancel(), "nothing is going any more");
        assert_eq!(traces(&session, &id).expect("the traces").len(), 2);

        // Save and reopen.
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let to = scratch.path().join("Divider.ailuros");
        let outcome = session
            .save_revision(&to, Expectation::absent())
            .expect("the save runs");
        assert!(
            matches!(outcome, SaveOutcome::Saved { .. } | SaveOutcome::Blocked { receipt: Some(_), .. }),
            "{outcome:?}"
        );
        let mut reopened = opened(&to);
        assert_eq!(experiments(&reopened), vec![id.clone()]);
        let reopened_sheet = Sheet::of(&reopened).expect("the reopened sheet");
        assert_eq!(reopened_sheet.digest, changed.digest, "R2 stays changed");

        // The earlier results are kept and identified as stale for the new input.
        let kept = traces(&reopened, &id).expect("the traces reopen");
        assert_eq!(kept, vec![ideal.clone(), loaded.clone()]);
        assert_ne!(ideal.inputs[&recipe_path(&id)], loaded.inputs[&recipe_path(&id)]);
        let original = &ideal.inputs[&reopened_sheet.path];
        assert_eq!(original, &loaded.inputs[&reopened_sheet.path]);
        let copy = &reopened.sources()[&input_path(original)];
        assert_eq!(copy.role, Role::Reference);
        assert_eq!(&copy.digest, original);
        assert_ne!(original, &reopened.sources()[&reopened_sheet.path].digest);
        let conditions = open(&reopened, &id).expect("the recipe reopens").conditions();
        for row in compare(&kept, &reopened_sheet.digest, &conditions) {
            assert!(row.ends_with("stale for the present inputs, kept with its own"), "{row}");
        }

        // A run on the reopened project answers the new R2: 2k ∥ 1k = 666.7 Ω under 1k.
        let fresh = run(&mut reopened).expect("the run after reopening");
        close(fresh.volts, 2.0, VOLT_TOLERANCE, "J1.2 with R2 = 2 kΩ under a 1 kΩ meter");
        close(fresh.source_amps, -3e-3, AMP_TOLERANCE, "source current with R2 = 2 kΩ");
        let rows = compare(
            &traces(&reopened, &id).expect("the traces"),
            &reopened_sheet.digest,
            &conditions,
        );
        assert_eq!(rows.len(), 3);
        assert!(rows[0].ends_with("kept with its own") && rows[1].ends_with("kept with its own"));
        assert!(rows[2].ends_with("current"), "{}", rows[2]);

        // ngspice absent: its own availability, an unverified comparison, the traces untouched.
        let before = traces(&reopened, &id).expect("the traces");
        assert!(reference_availability(&NoJobs).starts_with("unavailable"));
        let offered = offer_reference(&mut reopened, &id, &NoJobs).expect("it is offered");
        assert!(
            matches!(offered, ReferenceResult::Unverified { .. }),
            "{offered:?}"
        );
        assert!(offered.line().starts_with("unverified comparison, not a disagreement"));
        assert_eq!(traces(&reopened, &id).expect("the traces"), before);
    }

    /// The local ngspice a test runs, found as a builder would point Tools at it, and the shim
    /// that confines it: `lince-bounded-worker`, which answers `bounded-tool`.
    pub(in crate::driver::experiment) struct Present {
        program: std::path::PathBuf,
        pub(in crate::driver::experiment) version: String,
        shim: std::path::PathBuf,
        pub(in crate::driver::experiment) replies: RefCell<Vec<Reply>>,
    }

    impl Present {
        pub(in crate::driver::experiment) fn here() -> Present {
            let program = std::env::var_os("PATH")
                .and_then(|path| {
                    std::env::split_paths(&path)
                        .map(|folder| folder.join("ngspice"))
                        .find(|candidate| candidate.is_file())
                })
                .expect("ngspice is not on PATH: run inside `nix develop .#ailuros-tools`");
            let said = std::process::Command::new(&program)
                .arg("-v")
                .output()
                .expect("ngspice answers -v");
            let text = String::from_utf8_lossy(&said.stdout).into_owned();
            let version = text
                .split_whitespace()
                .find_map(|word| word.strip_prefix("ngspice-"))
                .unwrap_or_else(|| panic!("no version in `ngspice -v`: {text}"))
                .to_owned();
            let shim = std::env::var_os("LINCE_BOUNDED_WORKER")
                .map(std::path::PathBuf::from)
                .expect("LINCE_BOUNDED_WORKER names the built lince-bounded-worker");
            Present {
                program,
                version,
                shim,
                replies: RefCell::default(),
            }
        }
    }

    impl Jobs for Present {
        fn capabilities(&self) -> Vec<lince_ailuros_project::session::Capability> {
            vec![lince_ailuros_project::session::Capability {
                id: JobKind::Ngspice.id(),
                available: true,
                reason: None,
            }]
        }

        fn dispatch(
            &self,
            spec: &JobSpec,
        ) -> Result<lince_ailuros_project::jobs::Running, lince_ailuros_project::Error> {
            let outcome = super::super::worker::run_now(
                spec,
                self.program.clone(),
                &self.version,
                self.shim.clone(),
            );
            let running = lince_ailuros_project::jobs::Running {
                id: self.replies.borrow().len() as u64 + 1,
                kind: spec.kind,
                read_digest: spec.read_digest(),
            };
            self.replies.borrow_mut().push(Reply {
                running: running.clone(),
                outcome,
            });
            Ok(running)
        }

        fn cancel(
            &self,
            _running: &lince_ailuros_project::jobs::Running,
        ) -> Result<(), lince_ailuros_project::Error> {
            Ok(())
        }
    }

    /// `loaded_probe`'s reference comparison with ngspice present: the deck the experiment
    /// generates runs in the confined worker, and ngspice's own numbers agree with the native
    /// runs — 2.500 V and 5/3 V — within 1 mV and 1 µA, kept with the version it ran as.
    #[test]
    #[ignore = "needs ngspice on PATH and LINCE_BOUNDED_WORKER: nix develop .#ailuros-tools"]
    fn loaded_probe_with_ngspice() {
        let present = Present::here();
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let (id, _) = new_experiment(&mut session, "J1.2", None).expect("typed J1.2");
        let sheet = Sheet::of(&session).expect("the root sheet");
        let mut setup = open(&session, &id).expect("the recipe");
        setup.reference = Some(sheet.resolve("RET").expect("RET"));
        setup.source = Some(SourceSpec {
            plus: sheet.resolve("VIN").expect("VIN"),
            volts: 5.,
        });
        for (load, volts) in [(None, 2.5), (Some(1000.), 5. / 3.)] {
            setup.meter = Some(MeterSpec { load_ohms: load });
            save(&mut session, &setup).expect("the recipe stages");
            let native = run_native(&mut session, &id).expect("the native run");
            close(native.volts, volts, VOLT_TOLERANCE, "the native reading");
            assert!(reference_availability(&present).starts_with("available"));
            let offered = offer_reference(&mut session, &id, &present).expect("it is offered");
            let ReferenceResult::Running { asked, .. } = &offered else {
                panic!("dispatched: {offered:?}");
            };
            let reply = present.replies.borrow_mut().pop().expect("the worker answered");
            let landed = receive(&mut session, &id, asked, reply, &present);
            let ReferenceResult::Agrees {
                observed, solver, ..
            } = &landed
            else {
                panic!("ngspice agrees with the native run: {landed:?}");
            };
            assert_eq!(solver, &format!("ngspice {}", present.version));
            let printed = ngspice::printed(observed, &asked.vectors[0]).expect("printed");
            close(printed, volts, VOLT_TOLERANCE, "ngspice's own reading");
        }
    }

    /// A part value typed as the Lince value field reads it, SI with its unit, written in the
    /// sheet's own dialect and read back: the field's `1 MΩ` is never the sheet's `1m`.
    #[test]
    fn a_typed_part_value_is_written_in_the_sheet_dialect_and_read_back() {
        assert_eq!(sheet_value("2 kΩ", "Ω"), Ok((2000., "2k".to_owned())));
        assert_eq!(sheet_value("1 MΩ", "Ω"), Ok((1e6, "1M".to_owned())));
        assert_eq!(sheet_value("1 mΩ", "Ω"), Ok((1e-3, "1m".to_owned())));
        assert!(sheet_value("2k", "Ω").is_err(), "the unit is required");
        assert!(sheet_value("5 V", "Ω").is_err(), "another unit");

        let mut session = opened(std::path::Path::new(ARCHIVE));
        let (quantity, unit, written) =
            typed_part_value(&session, "R2", "2 kΩ").expect("R2 takes ohms");
        assert_eq!((quantity, unit, written.as_str()), (2000., "Ω", "2k"));
        assert!(typed_part_value(&session, "R2", "2 µF").is_err(), "R2 is in ohms");
        assert!(typed_part_value(&session, "R9", "2 kΩ").is_err(), "no R9");
        assert_eq!(written_value(&session, "R2"), Some(("1k".to_owned(), 1000.)));
        let edit = part_value_edit(&session, "R2", &written).expect("the edit");
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the edit applies");
        assert_eq!(written_value(&session, "R2"), Some(("2k".to_owned(), 2000.)));
    }

    /// The field reads SI with its unit; the sheet's Value is written in the sheet's own dialect
    /// and read back by the experiment's reader as the same number. `1 MΩ` is a megohm both
    /// ways and `1 mΩ` a milliohm; never the SPICE `1M`.
    #[test]
    fn a_typed_component_value_is_written_in_the_sheet_dialect() {
        assert_eq!(sheet_value("2 kΩ", "Ω"), Ok((2000., "2k".to_owned())));
        assert_eq!(sheet_value("1 MΩ", "Ω"), Ok((1e6, "1M".to_owned())));
        assert_eq!(sheet_value("1 mΩ", "Ω"), Ok((1e-3, "1m".to_owned())));
        assert_eq!(sheet_value("4.7 µF", "F"), Ok((4.7e-6, "4.7u".to_owned())));
        assert_eq!(sheet_value("100 nH", "H"), Ok((1e-7, "100n".to_owned())));
        for (entry, ohms) in [("72134.752 Ω", 72134.752), ("144269.504 Ω", 144269.504), ("2.2e-3 kΩ", 2.2)] {
            let (quantity, written) = sheet_value(entry, "Ω").unwrap();
            assert_eq!(quantity, ohms);
            assert_eq!(super::super::circuit::value(&written), Some(ohms));
        }
        // Every digit typed is kept: the scaled form carries them all.
        assert_eq!(
            sheet_value("1.0000000001 kΩ", "Ω"),
            Ok((1000.0000001, "1.0000000001k".to_owned()))
        );
        let bare = sheet_value("2k", "Ω").expect_err("no unit");
        assert!(bare.contains("needs an explicit unit"), "{bare}");
        assert_eq!(
            sheet_value("5 V", "Ω"),
            Err("5 V is in V, not Ω".to_owned())
        );
        assert_eq!(engineering(330.), "330");
        assert_eq!(engineering(2.2e-12), "2.2p");
        assert_eq!(engineering(1e-15), "0.001p");
        assert_eq!(engineering(-5.), "-5");
        assert_eq!(engineering(47e3), "47k");
    }
}
