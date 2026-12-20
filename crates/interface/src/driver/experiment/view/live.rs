//! The session's circuit, compiled for the bench (Ailuros Workbench, "Compile the selected
//! topology and part models into the native network groups in 13. Reuse
//! `crates/network-instruments/src/probe.rs`, `capture.rs`, `watch.rs` and `diagnosis.rs`. Keep one
//! authoritative solve per connected group. Views subscribe to committed samples. Resizing a view
//! or opening a second meter display cannot run a second circuit or duplicate an electrical
//! load.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | The selected topology | [`topology`]: the session's sheet and hierarchy ([`Sheet::of`], `hierarchy.rs`), its partition As drawn, the bench's contact groups As wired, the board's copper islands As routed, each by terminal identity |
//! | Part models | [`expand_models`]: each `assembly/model-selections.json` selection, its model ports resolved through the occurrence's binding records to sheet pins, expanded by `lince-mixed-signal`'s behavior evaluator in place of whatever the sheet's fields gave the part |
//! | Into the native network groups in 13 | [`Live::build`]: 13's own compiler (`compiled::compile_with`), the same design check, the same groups |
//! | `probe.rs`, `capture.rs` | Each group is a `lince-network-instruments` bench ([`Instruments`]), which owns its probes and its capture; the meter, the scope channel and the supply current are [`Probe`]s |
//! | `diagnosis.rs` | The design check `compile_with` runs on every modelled part and the experiment's supply, said at the parts as drawn ([`Live::findings`]) |
//! | `watch.rs` | A committed sample is a [`lince_network_instruments::Reading`] (the bench view keeps it) |
//! | One authoritative solve per connected group | One [`Instruments`] per group of the compiled circuit, built once per question; nothing else solves it. The run's clock ([`super::clock`]) holds the very same group ([`Solve`]), so advancing it and driving its controls is no second solve |
//! | No second circuit, no duplicated load | Attaching a meter is [`Live::observe`]: the previous probe is detached and the new one attached to the group that holds the observed terminal, so its input resistance is in that group exactly once |
//!
//! **The ports are the ones Ailuros 10 names.** The simulated supply drives `VIN` against `RET`,
//! which is node 0; the meter observes the selected terminal, or `SENSE` when nothing is selected,
//! against `RET`. Each is a net of that name on the sheet (its connector's pin when it has one), or
//! else the one symbol pin of that name. They are resolved on the sheet as drawn and bound to the
//! selected topology by terminal identity, so As wired drives the very lead As drawn names.
//!
//! **A selected model replaces, it is never mixed.** A part with a model selection is solved by
//! that model alone. A selection that cannot be used (its file, revision, interface or bindings)
//! blocks its part, said at its pins, rather than falling back to the sheet's value.

mod association;
mod storage;
pub(super) mod wiper;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_ailuros_project::bench::{Contacts, LayoutDoc};
use lince_ailuros_project::bindings::{self, Binding, Bindings};
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_ailuros_project::sources::{ModelSelection, read_model_selections};
use lince_ecad::kicad::sheet::PinId;
use lince_mixed_signal::behavior::{
    self, ControlSpec, Definition, Initial, OccurrenceKey, Origin, Setting,
    Supplied,
};
use lince_network_instruments::Bench as Instruments;
use lince_network_instruments::Setting as Drives;
use lince_network_instruments::experiment::{Experiment, Plan, Revision};
use lince_network_instruments::probe::{Probe, ProbeId};
use lince_network_solver::devices::Conditions;
use lince_network_solver::{Element, ElementId, Group, Model, Node};
use lince_wire::stepping::Value;

use super::super::checked::{Checked, Unsupported};
use super::super::inputs::{Address, Binding as BoundModel, Profile};
use super::super::circuit::{BLOCKED, Which};
use super::super::compiled::{Compiled, compile_with};
use super::super::editable::{METER, PERIOD_NS, STOP_NS, SUPPLY};
use super::super::selected::{Sheet, Terminal};
use super::clock::{Control, Expand, Shape, Solve, Turn, held};
use crate::driver::ailuros_project::circuit::bind;
use crate::driver::named_nets::graph::routed_partition;

/// The temperature a characterized part is evaluated at on the bench: 27 °C, where the circuit
/// studies' own `Temperature` starts. The bench has no temperature field of its own.
pub const ROOM: Conditions = Conditions { kelvin: 300.15 };

/// The simulation's positive input, as Ailuros 10 names it.
pub const VIN: &str = "VIN";
/// The terminal observed when nothing is selected.
pub const SENSE: &str = "SENSE";
/// The simulation reference, node 0.
pub const RET: &str = "RET";
/// The bench's typed supply voltage, in its staged values.
pub const SUPPLY_V: &str = "supply_v";
/// The scope's channel: a second display of the observed terminal, ideal.
pub const SCOPE: &str = "Scope channel A";

const LAYOUT: &str = "bench/layout.json";
const CONTACTS: &str = "bench/contacts.csv";
const ELECTRONICS: &str = "electronics/";

/// The meter, where it is attached.
struct Meter {
    observed: Terminal,
    /// `Ok(None)`: the observed terminal is on the reference's own conductor, so it reads 0 V and
    /// its input resistance is shorted out; nothing is attached.
    at: Result<Option<(usize, ProbeId)>, String>,
}

/// The session's circuit compiled once for one topology, one instrument bench per connected
/// group.
pub struct Live {
    /// The topology compiled.
    pub which: Which,
    /// The session's draft generation it was compiled at, as the builder reads it.
    pub revision: u64,
    /// What it read: every source's package path and digest.
    pub read: BTreeMap<String, String>,
    /// The selected part models, one line each.
    pub models: Vec<String>,
    /// The sheet as drawn: terminals are named, and ports and selections resolved, on it.
    drawn: Sheet,
    vin: Terminal,
    ret: Terminal,
    compiled: Compiled,
    /// One per connected group: the one solve of that group, shared with the run's clock.
    groups: Vec<Solve>,
    /// What the clock can set on this circuit: the simulated supply's setpoint, each part
    /// compiled to one element whose value a control sets, and each numeric control of a part's
    /// behavior model ([`controls`]).
    pub controls: Vec<Control>,
    /// The numeric controls of the parts' linked behavior models ([`turnable`]).
    turnable: Vec<Turnable>,
    /// The compiled circuit with the supply, without any probe's loading: what a run is given.
    circuit: Revision,
    meter: Option<Meter>,
    current: Result<(usize, ProbeId), String>,
    /// The simulated supply's element, whose current [`Live::supply_amps`] reads.
    supply: ElementId,
    /// The element id a loaded meter's resistance takes: above every compiled element.
    load: ElementId,
    /// Bench leads the sheet lacks, and refused model inputs.
    notes: Vec<String>,
}

impl Live {
    /// Compile the session's `which` topology with its part models and the simulated supply
    /// (`values[supply_v]` volts from `VIN` to `RET`), and give each connected group its bench.
    #[cfg(test)]
    pub fn build(
        session: &Session,
        which: Which,
        values: &BTreeMap<String, f64>,
    ) -> Result<Live, String> {
        Self::with_study(session,which,values,"")
    }

    pub(super) fn with_study(
        session: &Session, which: Which, values: &BTreeMap<String,f64>, active: &str,
    ) -> Result<Live,String> {
        let drawn = Sheet::of(session)?;
        let vin = port(&drawn, VIN)?;
        let ret = port(&drawn, RET)?;
        let volts = values
            .get(SUPPLY_V)
            .copied()
            .filter(|v| v.is_finite())
            .ok_or("the bench states no supply voltage; type one and apply it")?;
        let mut notes = Vec::new();
        let mut sheet = topology(session, which, &mut notes)?;
        if !active.is_empty() {
            sheet.profile = Some(Profile::load(session,active,false)?);
        }
        let (selections_path, selections) = selections(session)?;
        let bound = if selections.is_empty() {
            Bindings::new()
        } else {
            bindings_of(session)?
        };
        let revision = session.generation().0;
        let mut models = Vec::new();
        let mut supply = None;
        let mut compiled = compile_with(&sheet, &ret, ROOM, |checked| {
            let (lines, said) = expand_models(
                &sheet,
                checked,
                session,
                &selections,
                &bound,
                revision,
                false,
            );
            models = lines;
            if let Some(p) = &sheet.profile {
                p.confirm(&checked.behaviors)?;
            }
            notes.extend(said);
            let plus = checked
                .node(&vin)
                .ok_or_else(|| format!("{} is on no node", drawn.display(&vin)))?;
            let minus = checked
                .node(&ret)
                .ok_or_else(|| format!("{} is on no node", drawn.display(&ret)))?;
            supply = Some(checked.push(plus, minus, Model::Voltage { volts }));
            Ok(())
        })?;
        compiled.gaps = super::super::study::model_gaps(session, &sheet);
        let supply = supply.ok_or("the simulated supply was not placed")?;
        let built = std::mem::take(&mut compiled.groups);
        let mut elements: Vec<_> = built.iter().flat_map(|g| g.elements()).collect();
        elements.sort_by_key(|e| e.id);
        let mut read = read_set(
            session,
            &drawn,
            which,
            selections_path.as_deref(),
            &selections,
        );
        for b in compiled.checked.behaviors.values() {
            read.insert(b.file.clone(),b.digest.clone());
        }
        if let Some(profile) = &sheet.profile {
            let path = Profile::path(&profile.study)?;
            let bytes = session.bytes_of(&path).ok_or("Input study disappeared")?;
            read.insert(path,sha256_hex(bytes));
        }
        for path in read.keys() {
            session.require_current(path)?;
        }
        // The circuit is named by what it read, not by the session's edit count: an edit of a
        // file it does not read leaves its runs current.
        let circuit = Revision {
            name: format!("{which} · bench"),
            revision: read_revision(&read),
            reference: 0,
            elements,
        };
        let load = compiled
            .checked
            .elements
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            + 1;
        let groups: Vec<Solve> = built
            .into_iter()
            .enumerate()
            .map(|(i, g)| super::clock::solve(Instruments::new(&format!("group {}", i + 1), g)))
            .collect();
        let turnable = turnable(&compiled.checked);
        let controls = controls(&groups, &compiled, supply, &turnable);
        let mut names = BTreeSet::new();
        if let Some(c) = controls.iter().find(|c| !names.insert(c.name.clone())) {
            return Err(format!("Ambiguous bench control {}. Give each placement a distinct name.", c.name));
        }
        let current = supply_probe(&groups, supply, &compiled);
        Ok(Live {
            which,
            revision,
            read,
            models,
            drawn,
            vin,
            ret,
            compiled,
            groups,
            controls,
            turnable,
            circuit,
            meter: None,
            current,
            supply,
            load,
            notes,
        })
    }

    /// Take a wiring edit into the groups `before` was solving, when it is local.
    ///
    /// This compilation is the authority on what the circuit now is. When every solver group of
    /// it has exactly the nets of one group `before` solved, the edit only moved elements between
    /// existing nets (a lead moved to another row of the same group, a value changed, a meter's
    /// loading gone). Value edits are projected in one batch. Each group of `before` is carried over and changed through its own
    /// [`Group::remove`] and [`Group::insert`]: its time and its stored state stay, and it ends
    /// with exactly this compilation's elements. When a wire joined or separated solver groups,
    /// or a net appeared or went, nothing is carried: this compilation's groups stand as built.
    /// A carried group the solver refuses an edit on is a recompilation too, never a half edit.
    pub fn carry(&mut self, before: &Live) -> Rewired {
        if self.storage() != before.storage() {
            return Rewired::Recompiled;
        }
        self.carry_from(before.which, &before.groups, before.load)
    }

    /// [`Live::carry`] from the groups a compilation of `which` solved, whose meter loading was
    /// element `load`: the previous compilation's, or the circuit the run's clock holds
    /// ([`super::clock::Run::transfer`]). Nothing changes unless every group is carried.
    pub(crate) fn carry_from(&mut self, which: Which, before: &[Solve], load: ElementId) -> Rewired {
        if which != self.which {
            return Rewired::Recompiled;
        }
        if !same_nets(before, &self.groups) {
            return Rewired::Recompiled;
        }
        let mut carried = Vec::with_capacity(self.groups.len());
        let (mut removed, mut inserted) = (0, 0);
        for (i, next) in self.groups.iter().enumerate() {
            let (want, here) = {
                let next = held(next);
                // A preview can already have the meter attached. The bench
                // attaches that probe again after transferring the groups.
                let mut elements = next.group().elements();
                elements.retain(|e| e.id != self.load);
                (elements, nets_of(next.group()))
            };
            let Some(old) = before.iter().find(|b| nets_of(held(b).group()) == here) else {
                return Rewired::Recompiled;
            };
            let (state, had) = {
                let old = held(old);
                (old.group().get_state(), old.group().elements())
            };
            let Ok(mut group) = Group::from_state(&state) else {
                return Rewired::Recompiled;
            };
            let Some((gone, new)) = storage::revise(&mut group, &had, &want, load) else {
                return Rewired::Recompiled;
            };
            removed += gone;
            inserted += new;
            carried.push(super::clock::solve(Instruments::new(
                &format!("group {}", i + 1),
                group,
            )));
        }
        self.groups = carried;
        self.meter = None;
        self.controls = controls(&self.groups, &self.compiled, self.supply, &self.turnable);
        self.current = supply_probe(&self.groups, self.supply, &self.compiled);
        Rewired::InPlace {
            removed,
            inserted,
            groups: self.groups.len(),
        }
    }

    /// The terminal a selection names, by identity: a sheet pin, or a lead on a bench contact's
    /// conductor. With nothing selected, `SENSE`.
    pub fn terminal(
        &self,
        session: &Session,
        selection: Option<&ObjectRef>,
    ) -> Result<Terminal, String> {
        match selection.map(|object| (object, &object.key)) {
            Some((object, ObjectKey::SheetPin { .. })) => {
                self.drawn.selected(object).ok_or_else(|| {
                    format!(
                        "the selected pin is not a terminal of {}; select one of its pins",
                        self.drawn.path
                    )
                })
            }
            Some((_, ObjectKey::Contact { hole })) => hole_terminal(session, &self.drawn, hole),
            _ => port(&self.drawn, SENSE),
        }
    }

    /// The instance-qualified name of the part a terminal is on, such as `R2`.
    pub fn reference_of(&self, terminal: &Terminal) -> Option<String> {
        self.drawn
            .hierarchy
            .occurrence(&terminal.path, &terminal.symbol)
            .map(|_| self.drawn.hierarchy.part(&terminal.path, &terminal.symbol))
    }

    /// All units covered by a multi-unit selection use its one input study.
    pub(super) fn binding_at(&self, terminal: &Terminal) -> Option<Address> {
        let at = (terminal.path.clone(), terminal.symbol.clone());
        if self.bindings().contains_key(&at) {
            return Some(at);
        }
        let reference = self.reference_of(terminal)?;
        let checked = &self.compiled.checked;
        let mut models = self.bindings().iter().filter(|(_, b)| {
            b.key.occurrence == reference && checked.map.part_of(b.key.first_element)
                .is_some_and(|part| part.terminals.contains(terminal))
        });
        let (key, _) = models.next()?;
        models.next().is_none().then(|| key.clone())
    }

    pub(super) fn bindings(&self) -> &BTreeMap<Address, BoundModel> {
        &self.compiled.checked.behaviors
    }

    /// Attach the meter on `observed` against `RET`, ideal or with `ohms` of input resistance.
    /// The meter attached before is detached first, so its loading leaves its group before the
    /// new one enters: however often this is called, one meter loads the circuit at most once.
    pub fn observe(&mut self, observed: Terminal, ohms: Option<f64>) -> Result<(), String> {
        self.unobserve()?;
        let at = self.attach(&observed, ohms);
        self.meter = Some(Meter { observed, at });
        Ok(())
    }

    fn attach(
        &mut self,
        observed: &Terminal,
        ohms: Option<f64>,
    ) -> Result<Option<(usize, ProbeId)>, String> {
        let node = self.compiled.checked.node(observed).ok_or_else(|| {
            format!(
                "{} is not a terminal of the compiled design",
                self.drawn.display(observed)
            )
        })?;
        if node == 0 {
            return Ok(None);
        }
        if self.groups.is_empty() {
            return Err(unsolved(&self.compiled));
        }
        let at = self
            .groups
            .iter()
            .position(|b| held(b).group().has_node(node))
            .ok_or_else(|| {
                format!(
                    "{} is in no solve group: nothing modelled joins it to {}",
                    self.drawn.display(observed),
                    self.drawn.display(&self.ret)
                )
            })?;
        let probe = match ohms {
            Some(ohms) => Probe::meter(METER, node, 0, ohms, self.load),
            None => Probe::ideal(METER, node, 0),
        };
        held(&self.groups[at])
            .attach(probe)
            .map(|id| Some((at, id)))
            .map_err(|f| {
                format!(
                    "the meter cannot be attached at {}: {f}",
                    self.drawn.display(observed)
                )
            })
    }

    /// Detach the meter: its loading leaves its group.
    pub fn unobserve(&mut self) -> Result<(), String> {
        if let Some(Meter {
            at: Ok(Some((group, id))),
            ..
        }) = self.meter.take()
        {
            held(&self.groups[group])
                .detach(id)
                .map_err(|f| format!("the meter could not be detached: {f}"))?;
        }
        Ok(())
    }

    /// The meter's reading from its group's accepted state, or `None` with no meter attached.
    pub fn meter(&self) -> Option<Result<f64, String>> {
        let meter = self.meter.as_ref()?;
        Some(match &meter.at {
            Ok(None) => Ok(0.),
            Ok(Some((group, id))) => held(&self.groups[*group])
                .read(*id)
                .map_err(|f| format!("the meter could not be read: {f}")),
            Err(why) => Err(why.clone()),
        })
    }

    pub(super) fn endpoints(&self) -> Result<[Terminal; 3], String> {
        let meter = self.meter.as_ref().ok_or("Attach a meter first")?;
        Ok([self.vin.clone(), self.ret.clone(), meter.observed.clone()])
    }

    /// Where the meter is: `J1.2 (SENSE) against J1.3 (RET)`.
    pub fn observed(&self) -> Option<String> {
        self.meter.as_ref().map(|m| {
            format!(
                "{} against {}",
                self.drawn.display(&m.observed),
                self.drawn.display(&self.ret)
            )
        })
    }

    /// Current entering VIN on the simulated source. Negate this signed
    /// reading to display the current delivered to the bench.
    pub fn supply_amps(&self) -> Result<f64, String> {
        let (group, id) = self.current.as_ref().map_err(String::clone)?;
        held(&self.groups[*group])
            .read(*id)
            .map_err(|f| format!("the supply current could not be read: {f}"))
    }

    /// Every finding of the compiled topology, each said at the parts as drawn.
    pub fn findings(&self) -> Vec<String> {
        let c = &self.compiled;
        // The model gaps first, as every study says them: the unsupported parts of the compiled
        // design, then the library's gaps for the parts on this sheet.
        let mut out: Vec<String> = super::super::study::gaps(c);
        out.extend(c.unsolved.iter().map(|l| format!("not solved: {l}")));
        for lines in [&c.floating, &c.contradictory, &c.missing, &c.other] {
            out.extend(lines.iter().cloned());
        }
        out.extend(
            c.checked
                .excluded
                .iter()
                .map(|part| format!("{part} is left out of simulation")),
        );
        out.extend(self.notes.iter().cloned());
        // A line said twice word for word (a missing model is both a gap and a finding) is said
        // once, where it first appears.
        let mut seen = BTreeSet::new();
        out.retain(|line| seen.insert(line.clone()));
        out
    }

    /// What the topology compiled to, in one line.
    pub fn describe(&self) -> String {
        format!(
            "{} · supply {} to {} · {} · {}",
            self.which,
            self.drawn.display(&self.vin),
            self.drawn.display(&self.ret),
            self.compiled.groups_line(),
            if self.models.is_empty() {
                "no part model selected".to_owned()
            } else {
                self.models.join("; ")
            }
        )
    }

    /// The experiment a run is given, and its plan.
    pub fn experiment(&self, scope: bool) -> Result<(Plan, Experiment), String> {
        let experiment = self.recipe(scope)?;
        let plan = experiment.check(&self.circuit).map_err(|r| r.to_string())?;
        Ok((plan, experiment))
    }

    /// The question a run asks: the same compiled circuit, with the meter, the scope's ideal
    /// channel when `scope`, and the supply current as its probes.
    pub fn recipe(&self, scope: bool) -> Result<Experiment, String> {
        let mut probes = Vec::new();
        if let Some(meter) = &self.meter {
            match &meter.at {
                Ok(Some((group, id))) => {
                    let probe = held(&self.groups[*group])
                        .probe(*id)
                        .cloned()
                        .ok_or("the meter's probe is no longer attached")?;
                    if scope
                        && let lince_network_instruments::Quantity::Voltage { plus, minus } =
                            probe.quantity
                    {
                        probes.push(Probe::ideal(SCOPE, plus, minus));
                    }
                    probes.push(probe);
                }
                // On the reference's own conductor: 0 V by construction, nothing to run.
                Ok(None) => {}
                Err(why) => return Err(why.clone()),
            }
        }
        if let Ok((group, id)) = &self.current
            && let Some(probe) = held(&self.groups[*group]).probe(*id).cloned()
        {
            probes.push(probe);
        }
        let mut experiment = Experiment::new(
            &format!("Bench · {}", self.which),
            &self.circuit,
            PERIOD_NS,
            STOP_NS,
        );
        experiment.probes = probes;
        Ok(experiment)
    }

    /// What a run solves.
    pub fn circuit(&self) -> &Revision {
        &self.circuit
    }

    /// How many times `element` is in the solved groups: a loaded meter's resistance is there
    /// once, however many displays show it.
    #[cfg(test)]
    pub fn occurrences(&self, element: ElementId) -> usize {
        self.groups
            .iter()
            .flat_map(|b| held(b).group().elements())
            .filter(|e| e.id == element)
            .count()
    }

    /// The groups this compilation solves, as the run's clock mounts them.
    pub(crate) fn solves(&self) -> &[Solve] {
        &self.groups
    }

    /// The element a loaded meter takes, so a carry from these groups leaves it out.
    pub(crate) fn load(&self) -> ElementId {
        self.load
    }

    /// The circuit's topology without its values or its node numbers: each element of the
    /// compiled circuit (no probe's loading) as its part, its kind and the terminals on each of
    /// its two ends. Two compilations with one shape differ in values alone; any other edit —
    /// a lead in another row, a part added or gone, a joined or separated group — is a
    /// structural edit of the run ([`super::clock::Run::follow`]).
    pub(crate) fn shape(&self) -> Shape {
        let map = &self.compiled.checked.map;
        let ends = |node: Node| {
            let mut on: Vec<String> = map
                .terminals_on(node)
                .iter()
                .map(|t| self.drawn.display(t))
                .collect();
            on.sort();
            on
        };
        self.circuit
            .elements
            .iter()
            .map(|e| {
                let name = if e.id == self.supply {
                    "the simulated supply".to_owned()
                } else {
                    map.part_of(e.id)
                        .map_or_else(|| format!("element {}", e.id), |p| p.reference.clone())
                };
                let model = format!("{:?}", e.model);
                let kind = model
                    .split([' ', '{', '('])
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                (name, kind, ends(e.a), ends(e.b))
            })
            .collect()
    }

    /// The digest of the circuit's model: every element of the compiled circuit with its value,
    /// and the implementation it is. Equal digests are one model.
    pub(crate) fn model_digest(&self) -> String {
        sha256_hex(format!("{} {:?} {:?}", self.which, self.read, self.circuit.elements).as_bytes())
    }
}

/// Whether two sets of solving groups hold the same nets, group for group: the condition under
/// which one is carried into the other ([`Live::carry_from`]).
pub(crate) fn same_nets(a: &[Solve], b: &[Solve]) -> bool {
    let nets = |groups: &[Solve]| {
        let mut all: Vec<BTreeSet<Node>> = groups.iter().map(|g| nets_of(held(g).group())).collect();
        all.sort();
        all
    };
    nets(a) == nets(b)
}

/// The controls of a compiled circuit, each made a driven input of the group that holds its
/// element ([`Instruments::drive`]): the simulated supply's setpoint, then every part compiled to
/// exactly one element whose value a control sets — a resistor's resistance, a source's voltage
/// or current, a switch's state. A part a behavior model expands into several elements is set
/// through that model's own controls, never one element of it at a time, so it has none here.
/// A control drives the complete model, including all its other held controls.
struct Turnable {
    reference: String,
    owner: String,
    control: String,
    unit: String,
    min: f64,
    max: f64,
    rest: Value,
    elements: Vec<ElementId>,
    labels: Arc<BTreeMap<ElementId,String>>,
    expand: Expand,
}

fn turnable(checked: &Checked) -> Vec<Turnable> {
    let mut found = Vec::new();
    for binding in checked.behaviors.values() {
        let d = &binding.definition;
        if binding.refused.is_some() || d.controls.is_empty() { continue; }
        let Ok(again)=d.expand(&binding.key,&binding.base) else {continue};
        if again.elements.is_empty() || again.elements.iter().any(|e| {
            !checked.elements.contains(e) || checked.map.part_of(e.id).is_none_or(|p|p.reference!=binding.key.occurrence)
        }) {continue}
        let reference=binding.key.occurrence.clone();
        let Some(part) = checked.map.part_of(again.elements[0].id) else { continue };
        let owner = sha256_hex(format!("{} {:?}", binding.digest, part.terminals).as_bytes());
        let (definition,key,base)=(d.clone(),binding.key.clone(),binding.base.clone());
        let expand=Expand(Arc::new(move|held|{
            let mut inputs=base.clone();
            for name in definition.controls.keys(){
                let Some(&value)=held.get(&format!("{} {name}",key.occurrence)) else {continue};
                let setting=match value{
                    Value::Real(x)=>Supplied::number(x,Origin::Stimulus),
                    Value::Bool(x)=>Supplied::flag(x,Origin::Stimulus),
                    _=>return Err(format!("Invalid control type for {name}")),
                };
                inputs.values.insert(name.clone(),setting);
            }
            definition.expand(&key,&inputs)
              .map(|e|e.elements.into_iter().map(|el|(el.id,el.model)).collect())
              .map_err(|e|e.to_string())
        }));
        let labels=Arc::new(again.back_map.iter().map(|(id,p)|(*id,p.element_id.clone())).collect::<BTreeMap<_,_>>());
        for (control,spec) in &d.controls {
            let (unit,min,max)=match spec {
                ControlSpec::Numeric{unit,min,max,..}=>(unit.clone(),*min,*max),
                ControlSpec::Boolean{..}=>("1".into(),0.,1.),
            };
            let rest=match again.effective[control].setting{
                Setting::Number(x)=>Value::Real(x),
                Setting::Flag(b)=>Value::Bool(b),
            };
            found.push(Turnable{
                reference:reference.clone(), owner:owner.clone(),control:control.clone(),unit,min,max,rest,
                elements:again.elements.iter().map(|e|e.id).collect(),labels:labels.clone(),expand:expand.clone()
            });
        }
    }
    found
}

fn controls(
    groups: &[Solve],
    compiled: &Compiled,
    supply: ElementId,
    turnable: &[Turnable],
) -> Vec<Control> {
    let map = &compiled.checked.map;
    let mut elements_of: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &compiled.checked.elements {
        if let Some(part) = map.part_of(e.id) {
            *elements_of.entry(part.reference.as_str()).or_default() += 1;
        }
    }
    let mut found = Vec::new();
    for (at, solve) in groups.iter().enumerate() {
        let mut bench = held(solve);
        let elements = bench.group().elements();
        for element in elements {
            if turnable.iter().any(|t|t.elements.contains(&element.id)) {continue}
            let Some(setting) = Drives::of(element.model) else {
                continue;
            };
            let part = if element.id == supply {
                None
            } else {
                match map.part_of(element.id) {
                    Some(part) if elements_of.get(part.reference.as_str()) == Some(&1) => {
                        Some(part.reference.clone())
                    }
                    _ => continue,
                }
            };
            let name = match &part {
                None => super::clock::SUPPLY_SETPOINT.to_owned(),
                Some(reference) => format!(
                    "{reference} {}",
                    match setting {
                        Drives::Ohms => "resistance",
                        Drives::Volts => "voltage",
                        Drives::Amps => "current",
                        Drives::Closed => "switch",
                    }
                ),
            };
            let rest = match element.model {
                Model::Resistor { ohms } => Value::Real(ohms),
                Model::Voltage { volts } => Value::Real(volts),
                Model::Current { amps } => Value::Real(amps),
                Model::Switch { closed, .. } => Value::Bool(closed),
                _ => continue,
            };
            if let Ok(port) = bench.drive(element.id, &name) {
                let owner = map.part_of(element.id).map_or_else(
                    || "simulated supply".to_owned(),
                    |p| sha256_hex(format!("{:?}", p.terminals).as_bytes()),
                );
                found.push(Control {
                    name,
                    owner,
                    part,
                    setting,
                    rest,
                    group: at,
                    port,
                    turn: None,
                });
            }
        }
    }
    // Each model control: every element its model made driven at once, all of them or none.
    'turned: for t in turnable {
        let name = format!("{} {}", t.reference, t.control);
        let mut ports = Vec::with_capacity(t.elements.len());
        for &id in &t.elements {
            let Some(at)=groups.iter().position(|solve|held(solve).group().elements().iter().any(|e|e.id==id))
                else {continue 'turned};
            ports.push((at,id));
        }
        let Some(&(group,_))=ports.first() else {continue};
        found.push(Control {
            name,
            part: Some(t.reference.clone()),
            owner: t.owner.clone(),
            setting: if matches!(t.rest,Value::Bool(_)){Drives::Closed}else{Drives::Ohms},
            rest: t.rest,
            group,
            // Only native controls use a bench input port. A linked model
            // publishes a single batch directly to the coupled group.
            port: 0,
            turn: Some(Turn {
                unit: t.unit.clone(),
                min: t.min,
                max: t.max,
                ports,
                labels:t.labels.clone(),
                expand: t.expand.clone(),
            }),
        });
    }
    // The supply first, then the parts by name: the order a builder reads them in.
    found.sort_by(|a, b| (a.part.is_some(), &a.name).cmp(&(b.part.is_some(), &b.name)));
    found
}

/// What a wiring edit did to the solved groups ([`Live::carry`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewired {
    /// Every solver group kept its nets: `removed` elements were taken out of the groups already
    /// solving and `inserted` put into them, `groups` groups in all.
    InPlace {
        removed: usize,
        inserted: usize,
        groups: usize,
    },
    /// A wire joined or separated solver groups, or a net appeared or went: compiled again.
    Recompiled,
}

/// The nets a solver group holds: every element's terminals and its reference.
fn nets_of(group: &Group) -> BTreeSet<Node> {
    group
        .elements()
        .iter()
        .flat_map(|e| [e.a, e.b])
        .chain([group.reference()])
        .collect()
}

/// The supply's current probe, on the group that holds the supply.
fn supply_probe(
    groups: &[Solve],
    supply: ElementId,
    compiled: &Compiled,
) -> Result<(usize, ProbeId), String> {
    match groups
        .iter()
        .position(|b| held(b).group().elements().iter().any(|e| e.id == supply))
    {
        Some(at) => held(&groups[at])
            .attach(Probe::current(SUPPLY, supply))
            .map(|id| (at, id))
            .map_err(|f| format!("the supply current cannot be read: {f}")),
        None => Err(unsolved(compiled)),
    }
}

/// A revision number for what a compilation read: the leading 60 bits of the SHA-256 over every
/// path and digest, as 13's compiler numbers a sheet by its digest.
fn read_revision(read: &BTreeMap<String, String>) -> u64 {
    let text: String = read
        .iter()
        .map(|(path, digest)| format!("{path}\n{digest}\n"))
        .collect();
    u64::from_str_radix(&sha256_hex(text.as_bytes())[..15], 16).unwrap_or(0)
}

/// Why nothing is solved, in one line.
fn unsolved(compiled: &Compiled) -> String {
    if compiled.unsolved.is_empty() {
        "nothing is solved: no modelled part reaches the reference".to_owned()
    } else {
        format!("nothing is solved: {}", compiled.unsolved.join("; "))
    }
}

/// The terminal a port name stands for on `sheet`: the net of that name (its connector's pin when
/// it has one), or else the one symbol pin of that name.
fn port(sheet: &Sheet, name: &str) -> Result<Terminal, String> {
    let graph = &sheet.hierarchy.graph;
    let net = graph.names.values().any(|n| n.as_str() == name)
        || graph.net_names.values().any(|names| names.contains(name));
    if net {
        return sheet.resolve(name);
    }
    let mut named = Vec::new();
    for ((path, symbol), occurrence) in sheet.hierarchy.occurrences() {
        let Some(definition) = sheet.hierarchy.library(path, symbol) else {
            continue;
        };
        for pin in definition
            .pins
            .iter()
            .filter(|p| p.name == name && occurrence.pins.contains(&p.number))
        {
            named.push(Terminal {
                path: path.clone(),
                symbol: symbol.clone(),
                pin: pin.number.clone(),
            });
        }
    }
    named.sort();
    named.dedup();
    match named.len() {
        1 => Ok(named.remove(0)),
        0 => Err(format!(
            "no net and no pin is named {name} on {}: the bench's supply drives {VIN} against \
             {RET} and its meter observes {SENSE} unless a terminal is selected, the ports \
             Ailuros 10 names",
            sheet.path
        )),
        n => Err(format!(
            "{n} pins are named {name} ({}); name one net {name} on the sheet instead",
            named
                .iter()
                .map(|t| sheet.short(t))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The lead on a bench contact's conductor: the lead in that hole, else a lead in another hole
/// of the same conductive group.
fn hole_terminal(session: &Session, drawn: &Sheet, hole: &str) -> Result<Terminal, String> {
    let (Some(layout), Some(contacts)) = (session.bytes_of(LAYOUT), session.bytes_of(CONTACTS))
    else {
        return Err(format!(
            "contact {hole} is on no bench: this project has no {LAYOUT} and {CONTACTS}"
        ));
    };
    let layout = LayoutDoc::read(layout).map_err(|e| e.to_string())?;
    let contacts = Contacts::read(contacts).map_err(|e| e.to_string())?;
    let conductors = layout.conductors(Some(&contacts));
    let group = conductors.get(hole)
        .ok_or_else(|| format!("the board has no hole {hole}"))?;
    let occupied = contacts.occupied();
    let strip = conductors.iter()
        .filter_map(|(&name, id)| (id == group && name != hole).then_some(name));
    for socket in std::iter::once(hole).chain(strip) {
        if let Some(label) = occupied.get(socket)
            && let Ok(terminal) = drawn.resolve(label)
        {
            return Ok(terminal);
        }
    }
    Err(format!(
        "no lead of the sheet sits on {hole}'s conductor ({group}); select a terminal, or a \
         contact a lead is in"
    ))
}

/// The sheet with `which`'s partition in place of the drawn one, by terminal identity. As
/// drawn it is the sheet itself.
fn topology(session: &Session, which: Which, notes: &mut Vec<String>) -> Result<Sheet, String> {
    let sheet = Sheet::of(session)?;
    let groups: Vec<BTreeSet<PinId>> = match which {
        Which::AsDrawn => return Ok(sheet),
        Which::AsWired => {
            let bound = bind(session)?;
            let realized = bound.realized.ok_or(
                "As wired reads the bench, and this project has no bench yet: Add → Protoboard \
                 lays one",
            )?;
            notes.extend(realized.unknown.iter().map(|why| format!("bench: {why}")));
            realized.groups
        }
        Which::AsRouted => {
            let bound = bind(session)?;
            let projection = bound.projection.map_err(|why| {
                format!(
                    "As routed reads the board through the sheet's projection, and the sheet \
                     does not project: {why}"
                )
            })?;
            let (prototype, _) = bound
                .prototype
                .ok_or(
                    "As routed is read with the bench's assembly, and this project has no bench \
                     yet",
                )?
                .map_err(|why| format!("As routed: the bench's assembly does not derive: {why}"))?;
            let partition = routed_partition(&projection.document, &prototype)?;
            partition
                .groups
                .iter()
                .map(|g| {
                    g.iter()
                        .filter_map(|pin| projection.terminals.get(pin).cloned())
                        .collect::<BTreeSet<PinId>>()
                })
                .filter(|g| !g.is_empty())
                .collect()
        }
    };
    Ok(with_partition(sheet, which, groups))
}

/// Apply a partition expressed in sheet terminal identities. A saved
/// reference retains the partition it was compiled from.
pub(crate) fn with_partition(
    mut sheet: Sheet, which: Which, groups: Vec<BTreeSet<PinId>>,
) -> Sheet {
    let graph = &mut sheet.hierarchy.graph;
    graph.groups = groups;
    // The drawn names and loose ends belong to the drawn partition, by its group indices.
    graph.names.clear();
    graph.net_names.clear();
    graph.dangling.clear();
    graph.unwired_stacks.clear();
    graph.open.clear();
    sheet.digest = sha256_hex(
        format!(
            "{}\n{which}\n{:?}",
            sheet.digest, sheet.hierarchy.graph.groups
        )
        .as_bytes(),
    );
    sheet
}

/// The project's model selections and the file they are read from.
pub(crate) fn selections(
    session: &Session,
) -> Result<(Option<String>, Vec<ModelSelection>), String> {
    let path = lince_ailuros_project::sources::MODEL_SELECTIONS_PATH;
    if !session.sources().contains_key(path) {
        return Ok((None, Vec::new()));
    }
    let staged = session.require_current(path)?;
    let read = read_model_selections(&staged.bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok((Some(path.to_owned()), read))
}

/// Every binding record: the single-contact file when it holds a record, and every record under
/// `assembly/bindings/`. A pair held twice is refused.
pub(crate) fn bindings_of(session: &Session) -> Result<Bindings, String> {
    bindings::for_sheet(session.sources()).map_err(|e| e.to_string())
}

/// Resolve the exact sheet occurrence. A deleted copy cannot donate its
/// analysis or probe to a surviving sibling.
fn bound_terminal(sheet: &Sheet, record: &Binding) -> Option<Terminal> {
    let (path, symbol, pin) = (
        record.sheet_path.clone()?,
        record.symbol_uuid.as_ref()?,
        record.pin.as_ref()?,
    );
    sheet.hierarchy.occurrence(&path, symbol)?;
    let terminal = Terminal {
        path,
        symbol: symbol.clone(),
        pin: pin.clone(),
    };
    sheet.has(&terminal).then_some(terminal)
}

/// The definition a selection names, checked against what the selection pinned.
pub(crate) fn definition(session: &Session, selection: &ModelSelection) -> Result<Definition, String> {
    let bytes = &session.require_current(&selection.file)?.bytes;
    let definition = behavior::parse(bytes).map_err(|e| {
        format!(
            "its file {}",
            super::super::model::refused(&selection.file, bytes, &e)
        )
    })?;
    if definition.id != selection.model {
        return Err(format!(
            "{} holds model {}, not {}",
            selection.file, definition.id, selection.model
        ));
    }
    if definition.revision != selection.model_revision {
        return Err(format!(
            "the selection pins revision {} and {} holds revision {}",
            selection.model_revision, selection.file, definition.revision
        ));
    }
    super::super::model::pinned(&selection.file, Some(&selection.digest), bytes)?;
    let interface = definition
        .interface
        .split_once('/')
        .map(|(_, revision)| revision);
    if interface != Some(selection.interface_revision.as_str()) {
        return Err(format!(
            "the selection was made for interface revision {} and the model states {}; review \
             the port associations before using it",
            selection.interface_revision, definition.interface
        ));
    }
    Ok(definition)
}

/// Resolve the actual pins and sheet fields for a proposed revision. Check both
/// modes of the retained overrides without committing a selection or a run.
pub(crate) fn review_selection(
    session: &Session, selection: &ModelSelection, definition: Definition,
) -> Result<String, String> {
    let sheet = Sheet::of(session)?;
    let bound = bindings_of(session)?;
    let (_, mut choices) = selections(session)?;
    choices.retain(|s| s.occurrence != selection.occurrence);
    choices.push(selection.clone());
    let mapping = association::assignments(&sheet, &choices, &bound)
        .pop().ok_or("The proposed selection is missing.")?;
    mapping.ordered(&sheet, selection, &definition)?;
    let at = mapping.parts.first().cloned().ok_or("No component is selected.")?;
    let reference = sheet.hierarchy.part(&at.0, &at.1);
    let key = OccurrenceKey {
        occurrence: reference.clone(),
        ports: (1..=definition.ports.len() as u64).collect(),
        first_private_node: definition.ports.len() as u64 + 1,
        first_element: 1,
    };
    let mut model = BoundModel::new(
        selection.file.clone(), selection.digest.clone(), key, definition, session.generation().0,
    );
    model.bind(&sheet, &at, &selection.overrides)?;
    for enabled in [false, true] {
        model.base.overrides = enabled;
        model.definition.evaluate(&model.base).map_err(|e| format!("{reference} · {e}"))?;
    }
    Ok(reference)
}

/// Apply the same selected occurrence models as the bench to a circuit
/// that locates trigger crossings. A refused setting cannot certify a
/// replacement timer using the model's default instead.
pub(crate) fn switching_models(
    session: &Session, sheet: &Sheet, checked: &mut Checked,
) -> Result<Option<String>, String> {
    let (file, selected) = selections(session)?;
    if selected.is_empty() {
        return Ok(None);
    }
    let bound = bindings_of(session)?;
    let (_, refused) = expand_models(
        sheet, checked, session, &selected, &bound, session.generation().0, true,
    );
    if !refused.is_empty() {
        return Err(refused.join(" · "));
    }
    Ok(file.and_then(|p| session.bytes_of(&p).map(sha256_hex)))
}

/// Build every selected part model into `checked` in place of what the sheet's fields gave the
/// part: one line per model built, and one note per refused input.
///
/// Each model port goes through the selection's occurrence port to that occurrence's binding
/// record and its sheet pin. Timed settings arrive on each occurrence's own
/// clock control. Only an explicitly enabled study applies overrides.
fn expand_models(
    sheet: &Sheet,
    checked: &mut Checked,
    session: &Session,
    selections: &[ModelSelection],
    bound: &Bindings,
    revision: u64,
    switching: bool,
) -> (Vec<String>, Vec<String>) {
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    let assignments = association::assignments(sheet, selections, bound);
    for (selection, mapping) in selections.iter().zip(assignments) {
        let parts = &mapping.parts;
        let Some((path, symbol)) = parts.iter().next().cloned() else {
            notes.push(format!(
                "model {} revision {} is selected for occurrence {}, whose binding records name \
                 no pin of this sheet; no part is modelled by it",
                selection.model, selection.model_revision, selection.occurrence
            ));
            continue;
        };
        let reference = sheet.hierarchy.part(&path, &symbol);
        let built = definition(session, selection).and_then(|definition| {
            let terminals = mapping.ordered(sheet, selection, &definition)?;
            let ports = terminals.iter().map(|terminal| {
                checked.node(terminal).ok_or_else(|| format!("{} is on no node", sheet.display(terminal)))
            }).collect::<Result<Vec<_>, _>>()?;
            let private = definition.private().len();
            let first_private_node = match private {
                0 => 0,
                n => {
                    let first = checked.fresh_node();
                    for _ in 1..n {
                        checked.fresh_node();
                    }
                    first
                }
            };
            // model_part advances past the entire expansion, including the
            // drive and supply of a trigger-only definition.
            let first_element = checked.next_id();
            let key=OccurrenceKey{occurrence:reference.clone(),ports,first_private_node,first_element};
            let mut model=BoundModel::new(selection.file.clone(),selection.digest.clone(),key,definition,revision);
            model.bind(sheet,&(path.clone(),symbol.clone()),&selection.overrides)?;
            let expansion=model.definition.expand(&model.key,&model.base).map_err(|e|e.to_string())?;
            if expansion
                .initial
                .values()
                .any(|i| matches!(i, Initial::Equilibrium))
            {
                return Err(
                    "it asks for equilibrium initialization, which the bench does not solve \
                     before its readings"
                        .to_owned(),
                );
            }
            if !switching && expansion.trigger.is_some() {
                return Err(
                    "it carries a trigger, which switches at each crossing; the live bench holds                      one fixed circuit, so only Run compiled circuit runs it"
                        .to_owned(),
                );
            }
            Ok((model, expansion, terminals))
        });
        match built {
            Ok((model, expansion, terminals)) => {
                let definition=&model.definition;
                for refusal in &expansion.refusals {
                    notes.push(format!(
                        "{reference}: {} was refused ({}); its declared value stands",
                        refusal.object, refusal.reason
                    ));
                }
                let effective: Vec<String> = expansion
                    .effective
                    .iter()
                    .map(|(name, supplied)| match supplied.setting {
                        Setting::Number(v) => format!("{name} {v} ({:?})", supplied.origin),
                        Setting::Flag(b) => format!("{name} {b} ({:?})", supplied.origin),
                    })
                    .collect();
                lines.push(format!(
                    "{reference} · behavior model {} revision {} · {} element(s){}",
                    definition.id,
                    definition.revision,
                    expansion.elements.len(),
                    if effective.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", effective.join(", "))
                    }
                ));
                checked.model_part(&terminals, &reference, expansion.elements);
                if let Some(trigger) = expansion.trigger {
                    checked.triggers.push(trigger);
                }
                checked.limits.insert(reference.clone(), definition.limits.clone());
                checked.behaviors.insert((path,symbol),model);
            }
            Err(why) => {
                if switching {
                    notes.push(format!("{reference} · {why}"));
                }
                for (path, symbol) in parts {
                    let at: Vec<Terminal> = sheet
                        .hierarchy
                        .occurrence(path, symbol)
                        .map(|o| {
                            o.pins
                                .iter()
                                .map(|pin| Terminal {
                                    path: path.clone(),
                                    symbol: symbol.clone(),
                                    pin: pin.clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let part = sheet.hierarchy.part(path, symbol);
                    checked.model_part(&at, &part, Vec::new());
                    checked.unsupported.push(Unsupported {
                        part,
                        kind: format!(
                            "behavior model {} revision {} selected for it: {why}",
                            selection.model, selection.model_revision
                        ),
                        at,
                        analyses: BLOCKED.to_vec(),
                    });
                }
            }
        }
    }
    (lines, notes)
}

/// What a compilation read: the sheets and project file, the bench As wired, every KiCad file
/// As routed, and the selections, their models and the binding records they resolve through.
fn read_set(
    session: &Session,
    drawn: &Sheet,
    which: Which,
    selections_path: Option<&str>,
    selections: &[ModelSelection],
) -> BTreeMap<String, String> {
    let sources = session.sources();
    let mut paths: BTreeSet<String> = drawn.members().into_iter().collect();
    if which != Which::AsDrawn {
        paths.insert(LAYOUT.to_owned());
        paths.insert(CONTACTS.to_owned());
    }
    if which == Which::AsRouted {
        paths.extend(
            sources
                .keys()
                .filter(|p| p.starts_with(ELECTRONICS))
                .cloned(),
        );
    }
    if let Some(path) = selections_path {
        paths.insert(path.to_owned());
        paths.extend(selections.iter().map(|s| s.file.clone()));
        if !selections.is_empty() {
            paths.extend(
                sources
                    .keys()
                    .filter(|p| *p == bindings::ONE_PATH || p.starts_with(bindings::DIR_PATH))
                    .cloned(),
            );
        }
    }
    paths
        .into_iter()
        .filter_map(|p| {
            let digest = sources.get(&p)?.digest.clone();
            Some((p, digest))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::bench::JumperDoc;
    use lince_ailuros_project::bindings::{Association, Change};
    use lince_ailuros_project::objects::Discipline;
    use lince_ailuros_project::session::Edit;

    /// The divider the plan publishes: J1 VIN/SENSE/RET, R1 and R2 of 1k, nets VIN, SENSE, RET.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
    );
    const TOLERANCE: f64 = 1e-9;

    pub(crate) fn apply(session: &mut Session, edit: Edit) {
        let preview = session.preview(&edit).expect("it previews");
        session.apply(preview).expect("it applies");
    }

    pub(crate) fn values() -> BTreeMap<String, f64> {
        BTreeMap::from([(SUPPLY_V.to_owned(), 5.)])
    }

    /// The divider with a board under its contact table: rows of five letters (`A1`–`E1` one
    /// strip), and W1 and W2 its jumpers.
    pub(crate) fn divider() -> Session {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        session.install_writer(Discipline::Assembly, bindings::writer);
        let mut layout = LayoutDoc::strips("test-board", 10, "ABCDE", 2_540_000).expect("a board");
        for (id, part) in [(1, "W1"), (2, "W2")] {
            layout.jumpers.insert(
                id,
                JumperDoc {
                    part: part.to_owned(),
                    bends: Vec::new(),
                    rgb: [0, 0, 0],
                },
            );
        }
        apply(
            &mut session,
            Edit::Source {
                path: LAYOUT.to_owned(),
                bytes: layout.write().expect("the board writes"),
            },
        );
        session
    }

    pub(crate) fn sense(live: &Live, session: &Session) -> Terminal {
        live.terminal(session, None).expect("SENSE resolves")
    }

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() < TOLERANCE, "{what}: {got} ≠ {want}");
    }

    #[test]
    fn the_session_divider_reads_the_specification_values_once_per_load() {
        let session = divider();
        for which in [Which::AsDrawn, Which::AsWired] {
            let mut live = Live::build(&session, which, &values()).expect("it compiles");
            let observed = sense(&live, &session);
            assert_eq!(live.reference_of(&observed).as_deref(), Some("J1"));
            live.observe(observed.clone(), None).expect("ideal");
            close(live.meter().expect("a meter").expect("reads"), 2.5, "ideal");
            // 5 V across 2 kΩ, delivered out of the supply's positive terminal.
            close(live.supply_amps().expect("reads"), -2.5e-3, "supply");
            assert_eq!(
                live.observed().as_deref(),
                Some("J1.2 (SENSE) against J1.3 (RET)")
            );

            // A 1 kΩ meter: 5/3 V, its resistance in the circuit once, however often attached.
            live.observe(observed.clone(), Some(1000.)).expect("loaded");
            live.observe(observed.clone(), Some(1000.)).expect("again");
            close(
                live.meter().expect("a meter").expect("reads"),
                5. / 3.,
                "loaded",
            );
            assert_eq!(live.occurrences(live.load), 1);
            // The run is given the circuit without the load: its probe brings it.
            assert!(live.circuit().elements.iter().all(|e| e.id != live.load));
            let (_, experiment) = live.experiment(true).expect("it plans");
            assert_eq!(experiment.probes.len(), 3, "scope, meter, supply current");

            // Detached, the ideal reading is back and the load is gone.
            live.unobserve().expect("detached");
            assert!(live.meter().is_none());
            assert_eq!(live.occurrences(live.load), 0);
            live.observe(observed, None).expect("ideal again");
            close(
                live.meter().expect("a meter").expect("reads"),
                2.5,
                "restored",
            );
        }
    }

    #[test]
    fn a_jumper_in_the_wrong_row_changes_as_wired_and_leaves_as_drawn() {
        let mut session = divider();
        let contacts =
            String::from_utf8(session.bytes_of(CONTACTS).expect("staged").to_vec()).expect("text");
        apply(
            &mut session,
            Edit::Source {
                path: CONTACTS.to_owned(),
                bytes: contacts.replace("W1,2,C6", "W1,2,E3").into_bytes(),
            },
        );
        let mut wired = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let observed = sense(&wired, &session);
        wired
            .observe(observed.clone(), Some(1000.))
            .expect("attached");
        // SENSE now shares RET's conductor: 0 V, and the meter's load is shorted out.
        close(
            wired.meter().expect("a meter").expect("reads"),
            0.,
            "shorted",
        );
        assert_eq!(wired.occurrences(wired.load), 0);
        // R1.2 is stranded, so the supply drives nothing.
        close(wired.supply_amps().expect("reads"), 0., "open");

        let mut drawn = Live::build(&session, Which::AsDrawn, &values()).expect("compiles");
        drawn.observe(observed, None).expect("attached");
        close(
            drawn.meter().expect("a meter").expect("reads"),
            2.5,
            "drawn",
        );
        assert_ne!(wired.read, drawn.read, "As wired read the bench too");
    }

    /// The divider's contact table with `from` replaced by `to`, as one edit of the table.
    pub(crate) fn rewire(session: &mut Session, from: &str, to: &str) {
        let contacts =
            String::from_utf8(session.bytes_of(CONTACTS).expect("staged").to_vec()).expect("text");
        assert!(contacts.contains(from), "the table holds {from:?}");
        apply(
            session,
            Edit::Source {
                path: CONTACTS.to_owned(),
                bytes: contacts.replace(from, to).into_bytes(),
            },
        );
    }

    /// Workbench, "Recompute connectivity on a wiring edit": a lead moved between two nets of the
    /// one solving group is carried into that group through its own remove and insert, and a
    /// wire that makes a new net is compiled again. Both answer what a fresh compilation answers,
    /// worked by hand: R1 from VIN to RET leaves SENSE on R2 alone, 0 V, and the supply drives
    /// 5 V across 1 kΩ, 5 mA; with W2 gone R2 hangs from SENSE, which follows VIN, 5 V, and the
    /// supply drives nothing.
    #[test]
    fn a_local_wiring_edit_is_carried_in_place_and_a_new_net_recompiles() {
        let mut session = divider();
        let mut before = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let observed = sense(&before, &session);
        before
            .observe(observed.clone(), Some(1000.))
            .expect("a loaded meter");

        // R1.2 from B6 (SENSE, through W1) to B3, RET's row.
        rewire(&mut session, "R1,2,B6", "R1,2,B3");
        let mut after = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        assert_eq!(
            after.carry(&before),
            Rewired::InPlace {
                removed: 1,
                inserted: 1,
                groups: 1
            }
        );
        // The meter's loading left with the old group; the bench attaches it again.
        assert!(after.meter().is_none());
        assert_eq!(after.occurrences(before.load), 0);
        after.observe(observed.clone(), None).expect("ideal");
        close(after.meter().expect("a meter").expect("reads"), 0., "SENSE");
        close(after.supply_amps().expect("reads"), -5e-3, "supply");
        let fresh = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let elements = |live: &Live| {
            let mut all: Vec<Element> = live
                .groups
                .iter()
                .flat_map(|b| held(b).group().elements())
                .collect();
            all.sort_by_key(|e| e.id);
            all
        };
        assert_eq!(
            elements(&after),
            elements(&fresh),
            "the carried group is the compiled one"
        );

        // R1.2 back on B6, and W2 out: R2.2's row is a net of its own, so nothing is carried.
        rewire(&mut session, "R1,2,B3", "R1,2,B6");
        rewire(&mut session, "W2,1,C3\nW2,2,C7\n", "");
        let mut split = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        assert_eq!(split.carry(&after), Rewired::Recompiled);
        split.observe(observed, None).expect("ideal");
        close(split.meter().expect("a meter").expect("reads"), 5., "SENSE");
        close(split.supply_amps().expect("reads"), 0., "supply");
    }

    /// Workbench, "test a powered input disconnected from its return. Keep that group's last
    /// reading visibly stale until the circuit is solvable again": J1.3, the supply's return, is
    /// lifted off the board, so nothing is solved; the meter's 2.5 V stays, said stale, through
    /// every recompilation; with the lead back the same terminal reads 2.5 V again.
    #[test]
    fn a_powered_input_disconnected_from_its_return_stays_stale_until_solvable() {
        let mut session = divider();
        let mut kept = super::super::Kept::new();
        kept.run(Which::AsWired);
        let mut live = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let observed = sense(&live, &session);
        live.observe(observed.clone(), None).expect("ideal");
        let question = (observed.clone(), None);
        kept.ask(&question);
        close(
            kept.meter(live.meter().expect("a meter")).expect("reads"),
            2.5,
            "ideal",
        );
        close(
            kept.supply(live.supply_amps()).expect("reads"),
            -2.5e-3,
            "supply",
        );

        rewire(&mut session, "J1,3,A3\n", "");
        let Err(why) = Live::build(&session, Which::AsWired, &values()) else {
            panic!("a supply with no return is solved");
        };
        assert!(
            why.contains("J1.3") && why.contains("cannot be the reference"),
            "{why}"
        );
        for _ in 0..2 {
            // The same question, asked again after each recompilation, keeps its sample.
            kept.ask(&question);
            assert_eq!(
                kept.meter(Err(why.clone())),
                Err(format!("{why} · last valid 2.500000 V, stale"))
            );
            assert_eq!(
                kept.supply(Err(why.clone())),
                Err(format!("{why} · last valid -0.002500 A, stale"))
            );
        }

        rewire(&mut session, "J1,2,A2\n", "J1,2,A2\nJ1,3,A3\n");
        let mut back = Live::build(&session, Which::AsWired, &values()).expect("solvable again");
        back.observe(observed.clone(), None)
            .expect("rebound by identity");
        kept.ask(&question);
        close(
            kept.meter(back.meter().expect("a meter")).expect("reads"),
            2.5,
            "reconnected",
        );

        // Another terminal or another implementation is another question: no stale answer.
        let other = (
            back.terminal(&session, None).expect("SENSE"),
            Some(1000f64.to_bits()),
        );
        kept.ask(&other);
        assert_eq!(kept.meter(Err("x".to_owned())), Err("x".to_owned()));
        kept.run(Which::AsDrawn);
        assert_eq!(kept.supply(Err("y".to_owned())), Err("y".to_owned()));
    }

    /// A 2 kΩ resistor model selected for R2 through R2's own binding records.
    fn select_r2(session: &mut Session, revision: &str) {
        let r2 = Sheet::of(session)
            .expect("reads")
            .hierarchy
            .by_reference("R2")
            .remove(0);
        let document = serde_json::json!({
            "schema": behavior::SCHEMA,
            "id": "resistor-2000-ohm",
            "revision": "1",
            "interface": "resistor/1",
            "evaluator": behavior::EVALUATORS[0],
            "ports": ["A", "B"],
            "elements": [
                {"id": "body", "kind": "resistor", "pins": ["A", "B"],
                 "ohms": {"value": 2000.0, "unit": "ohm"}}
            ],
            "analyses": ["dc", "transient"],
            "limits": {"value": "2000 ohm", "temperature": "unmodeled"},
            "provenance": {"origin": "a test", "validation": "analytic only"},
        });
        let bytes = serde_json::to_vec_pretty(&document).expect("writes");
        let digest = lince_ailuros_project::session::sha256_hex(&bytes);
        let mut edits = vec![Edit::Source {
            path: "experiments/resistor-2000-ohm.json".to_owned(),
            bytes,
        }];
        for pin in ["1", "2"] {
            edits.push(Edit::Binding(Change::Define {
                occurrence: "r2-place".to_owned(),
                port: pin.to_owned(),
            }));
            edits.push(Edit::Binding(Change::Bind {
                occurrence: "r2-place".to_owned(),
                port: pin.to_owned(),
                to: Association::Sheet {
                    sheet_path: r2.0.clone(),
                    symbol_uuid: r2.1.clone(),
                    pin: pin.to_owned(),
                },
            }));
        }
        edits.push(Edit::Model {
            occurrence: "r2-place".to_owned(),
            selection: ModelSelection {
                occurrence: "r2-place".to_owned(),
                variant: "R_2k".to_owned(),
                interface_revision: "1".to_owned(),
                model: "resistor-2000-ohm".to_owned(),
                model_revision: revision.to_owned(),
                file: "experiments/resistor-2000-ohm.json".to_owned(),
                digest,
                ports: BTreeMap::from([
                    ("A".to_owned(), "1".to_owned()),
                    ("B".to_owned(), "2".to_owned()),
                ]),
                overrides: BTreeMap::new(),
            },
        });
        apply(session, Edit::Batch(edits));
    }

    #[test]
    fn a_selected_part_model_replaces_the_sheet_value() {
        let mut session = divider();
        select_r2(&mut session, "1");
        for which in [Which::AsDrawn, Which::AsWired] {
            let mut live = Live::build(&session, which, &values()).expect("compiles");
            assert_eq!(live.models.len(), 1, "{:?}", live.models);
            assert!(
                live.models[0].starts_with("R2 · behavior model resistor-2000-ohm revision 1"),
                "{:?}",
                live.models
            );
            let observed = sense(&live, &session);
            live.observe(observed, None).expect("ideal");
            // 5 V × 2 kΩ / 3 kΩ: the model, not the sheet's 1k.
            close(
                live.meter().expect("a meter").expect("reads"),
                10. / 3.,
                "modelled",
            );
            assert!(live.read.contains_key("experiments/resistor-2000-ohm.json"));
        }
    }

    #[test]
    fn selected_ports_replace_only_their_component_and_reject_overlap() {
        let mut session = divider();
        select_r2(&mut session, "1");
        let sheet = Sheet::of(&session).unwrap();
        let (path, r1) = sheet.hierarchy.by_reference("R1").remove(0);
        let (r2_path, r2) = sheet.hierarchy.by_reference("R2").remove(0);
        let extra = |occurrence: &str, port: &str, path: &str, symbol: &str, pin: &str| {
            vec![
                Edit::Binding(Change::Define { occurrence: occurrence.into(), port: port.into() }),
                Edit::Binding(Change::Bind {
                    occurrence: occurrence.into(), port: port.into(),
                    to: Association::Sheet {
                        sheet_path: path.into(), symbol_uuid: symbol.into(), pin: pin.into(),
                    },
                }),
            ]
        };
        apply(&mut session, Edit::Batch(extra("r2-place", "sense", &path, &r1, "1")));
        let mut live = Live::build(&session, Which::AsDrawn, &values()).unwrap();
        let observed = sense(&live, &session);
        live.observe(observed, None).unwrap();
        close(live.meter().unwrap().unwrap(), 10. / 3., "R1 is still present");

        let (_, mut all) = selections(&session).unwrap();
        let mut selection = all.pop().unwrap();
        let model = definition(&session, &selection).unwrap();
        selection.ports.insert("B".into(), "sense".into());
        assert!(review_selection(&session, &selection, model.clone()).is_err());
        selection.ports.insert("B".into(), "1".into());
        assert!(review_selection(&session, &selection, model.clone()).is_err());
        selection.ports.insert("B".into(), "2".into());
        selection.occurrence = "same-r2".into();
        let mut edits = extra("same-r2", "1", &r2_path, &r2, "1");
        edits.extend(extra("same-r2", "2", &r2_path, &r2, "2"));
        edits.push(Edit::Model { occurrence: selection.occurrence.clone(), selection: selection.clone() });
        apply(&mut session, Edit::Batch(edits));
        let why = review_selection(&session, &selection, model).unwrap_err();
        assert!(why.contains("Two model selections cover R2"), "{why}");
        let mut live = Live::build(&session, Which::AsDrawn, &values()).unwrap();
        assert!(live.models.is_empty());
        assert!(live.findings().join(" ").contains(&why));
        let observed = sense(&live, &session);
        live.observe(observed, None).unwrap();
        assert!(live.meter().unwrap().is_err());
    }

    /// Behavior, "Use the manifest digest to pin the file", at the bench: R2's model file
    /// rewritten to 3 kΩ while it keeps revision 1 no longer matches the digest the selection
    /// pinned, so R2 is refused by digest and nothing is solved from the edited bytes (5 V × 3k / 4k
    /// = 3.75 V would be the edited model's reading, 10/3 V the pinned one's).
    #[test]
    fn a_model_edited_without_a_new_revision_is_refused_by_digest_at_the_bench() {
        let mut session = divider();
        select_r2(&mut session, "1");
        let file = "experiments/resistor-2000-ohm.json";
        let held = String::from_utf8(session.bytes_of(file).expect("the model").to_vec())
            .expect("text");
        let edited = held.replace("2000.0", "3000.0");
        assert_ne!(edited, held, "the value was edited");
        assert!(edited.contains("\"revision\": \"1\""), "the revision is kept");
        apply(
            &mut session,
            Edit::Source {
                path: file.to_owned(),
                bytes: edited.into_bytes(),
            },
        );
        let mut live = Live::build(&session, Which::AsDrawn, &values()).expect("compiles");
        assert!(live.models.is_empty(), "{:?}", live.models);
        let findings = live.findings().join("\n");
        assert!(
            findings.contains("R2") && findings.contains("changed without a new revision"),
            "{findings}"
        );
        let observed = sense(&live, &session);
        live.observe(observed, None).expect("observed");
        assert!(live.meter().expect("a meter").is_err(), "not solved from the edited bytes");
    }

    #[test]
    fn a_selection_that_cannot_be_used_blocks_its_part() {
        let mut session = divider();
        select_r2(&mut session, "7");
        let mut live = Live::build(&session, Which::AsDrawn, &values()).expect("compiles");
        assert!(live.models.is_empty());
        let findings = live.findings().join("\n");
        assert!(
            findings.contains("R2") && findings.contains("pins revision 7"),
            "{findings}"
        );
        // Not solved with the sheet's 1k instead.
        let observed = sense(&live, &session);
        live.observe(observed, None).expect("observed");
        assert!(live.meter().expect("a meter").is_err());
    }

    /// The bench's meter binding (`Binding`, Workbench "Recompute connectivity on a wiring
    /// edit"): contact A2 names J1.2; a wiring edit that puts R2.1 in A2 and J1.2 in E2, on the
    /// same strip, leaves the meter on J1.2 while A2 stays selected. Detaching clears the binding,
    /// and A2 then names what is in it now.
    #[test]
    fn the_meter_stays_on_the_terminal_it_named_until_it_is_detached() {
        let mut session = divider();
        let selection = Some(crate::driver::named_nets::graph::contact_ref(
            session.project(),
            "A2",
        ));
        let mut binding = super::super::Binding::default();
        let live = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let named = binding
            .observe(&selection, || live.terminal(&session, selection.as_ref()))
            .expect("A2 holds J1.2");

        rewire(&mut session, "J1,2,A2", "J1,2,E2");
        rewire(&mut session, "R2,1,D2", "R2,1,A2");
        let mut next = Live::build(&session, Which::AsWired, &values()).expect("compiles");
        let now_in_a2 = next
            .terminal(&session, selection.as_ref())
            .expect("A2 holds R2.1");
        assert_ne!(now_in_a2, named, "another part's lead is in A2 now");
        let bound = binding
            .observe(&selection, || {
                panic!("a selection that has not changed is not resolved again")
            })
            .expect("bound");
        assert_eq!(bound, named);
        next.observe(bound, None).expect("ideal");
        assert_eq!(
            next.observed().as_deref(),
            Some("J1.2 (SENSE) against J1.3 (RET)")
        );
        close(
            next.meter().expect("a meter").expect("reads"),
            2.5,
            "J1.2 is still on SENSE",
        );

        // Detached: nothing is bound, and A2 names its new occupant.
        binding.clear();
        assert!(binding.0.is_none());
        let renamed = binding
            .observe(&selection, || next.terminal(&session, selection.as_ref()))
            .expect("A2 holds R2.1");
        assert_eq!(renamed, now_in_a2);
        next.observe(renamed, None).expect("ideal");
        assert_eq!(
            next.observed().as_deref(),
            Some("R2.1 (SENSE) against J1.3 (RET)")
        );
    }
}
