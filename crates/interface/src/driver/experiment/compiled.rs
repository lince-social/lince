//! The project's design compiled into solve groups and run (Ailuros 13, "Compile the chosen
//! hierarchy, parameters and pin mappings into solve groups for `lince-network-solver`.
//! Generalize Small circuit, the filter and the powered lamp to newly drawn networks. Report
//! floating references, contradictory sources and missing models against the original parts.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | The chosen hierarchy | [`Sheet::of`](super::selected::Sheet::of) reads the root sheet and every sub-sheet it places ([`super::hierarchy`]); each placement is its own set of parts |
//! | Parameters | `${NAME}` in a value or in `Sim.Params`, from the placing sheet's fields or the project's text variables ([`super::hierarchy::Hierarchy::substitute`]) |
//! | Pin mappings | `Sim.Pins` decides which symbol pin is each element's `+` ([`super::model`]) |
//! | Into solve groups | [`compile`]: the part of the design that reaches the chosen reference, through `lince_network_solver::groups` |
//! | Small circuit, the filter, the powered lamp | [`Compiled::run`]: any drawn network, its watched terminal and threshold crossing, every source's current, every part's voltage, current and power ([`Reading`]) and every lamp's power and brightness |
//! | A part whose model carries a trigger | [`Compiled::run_framed`]: the blinking lamp's Schmitt trigger (`Blink.lingua`) attached to its solve group, each crossing located by the solver and the drive switched on the next microstep, every edge kept; its draw from its supply, counted once in that supply's current, and what its model leaves out; read at a display's frames, which move no edge |
//! | Floating references, contradictory sources, missing models | [`Compiled::floating`], [`Compiled::contradictory`], [`Compiled::missing`]: `lince-network-instruments`' design check and the part models, each said at the parts as drawn (`R3 on Stage B`) and their terminals |
//!
//! **Nothing is solved that is not the drawn circuit.** A part with no model on the solved
//! circuit, a source contradiction or any other design-check error leaves the group unbuilt and
//! says why ([`Compiled::unsolved`]); a part that does not reach the reference is reported as a
//! floating reference and the rest is solved without it.
//!
//! In the Castle: `Compile circuit` (at the typed `Reference terminal`), `Run compiled circuit`
//! (`Run span`, `Watch terminal`, `Crossing volts`, `Display frame`), and the values `Solve
//! groups`, `Compile findings` and `Compiled run`.
//!
//! **A trigger is solved only by a run.** [`compile`] keeps every trigger a linked behavior model
//! declares ([`Checked::triggers`]) and attaches it to its group at its initial level, so the
//! drawn initial state is the trigger's own. Everything else that reads one fixed revision of the
//! circuit — [`compile_with`]'s instruments and bench, and the operating point, frequency and noise
//! studies ([`Compiled::fixed`]) — refuses it by name rather than hold its drive stuck.

use std::collections::{BTreeMap, BTreeSet};

use lince_mixed_signal::trigger::{Edge, Level, Trigger, run_together};
use lince_network_instruments::diagnosis::{self, Kind, Severity};
use lince_network_solver::devices::Conditions;
use lince_network_solver::{
    Crossing, Element, ElementId, Group, Model, Monitor, Node, State, Threshold,
};

use super::checked::Checked;
use super::model::brightness;
use super::selected::{Sheet, Terminal};

/// The solver authority of a compiled design.
pub const AUTHORITY: u64 = 132;

/// The longest simulated span one run takes, nanoseconds: two minutes, so the blinking lamp's
/// one-minute checks (`Blink.lingua`) run through their last edge.
pub const MAX_SPAN_NS: u64 = 120_000_000_000;

/// The design compiled once, at one reference.
pub struct Compiled {
    /// The root sheet it was read from.
    pub path: String,
    /// The design digest it was read at.
    pub digest: String,
    /// The reference, as the builder reads it.
    pub reference: String,
    /// The parts, nodes and characterized devices compiled, at the stated conditions.
    pub(super) checked: Checked,
    /// The solve groups that reach the reference.
    pub(super) groups: Vec<Group>,
    initial: Vec<State>,
    /// Each group's triggers, attached at their initial level in its drawn initial state.
    triggers: Vec<Vec<Trigger>>,
    /// One line per solve group: its parts and its size.
    pub solved: Vec<String>,
    /// Parts that do not reach the reference, and nets with no DC path to it.
    pub floating: Vec<String>,
    /// Sources and stored voltages or currents that over-determine the circuit.
    pub contradictory: Vec<String>,
    /// Parts with no model: unknown devices, unstated quantities, undefined parameters,
    /// incomplete pin maps, values out of their model's domain.
    pub missing: Vec<String>,
    /// Every other design-check finding.
    pub other: Vec<String>,
    /// Why no solve group was built, when none was.
    pub unsolved: Vec<String>,
    /// Every placed part whose library side a study cannot use — its symbol outside the
    /// project's library, its behavior model absent, unreadable or refused — as
    /// `<ref>: <model> unsupported · <reason>` ([`super::study::model_gaps`]). Empty from
    /// [`compile`], which holds no session; the caller that holds one fills it.
    pub gaps: Vec<String>,
}

/// What one run read.
#[derive(Clone, Debug, PartialEq)]
pub struct Ran {
    /// The span it ran, nanoseconds.
    pub span_ns: u64,
    /// The watched terminal as the builder reads it, and its volts at the end.
    pub watched: Option<(String, f64)>,
    /// The threshold watched, and when and which way the terminal crossed it.
    pub crossing: Option<(f64, Option<(u64, Crossing)>)>,
    /// Every source: its part and the amperes it delivers.
    pub sources: Vec<(String, f64)>,
    /// Every lamp: its part, its watts, its rated watts and its brightness.
    pub lamps: Vec<(String, f64, f64, f64)>,
    /// Every edge a trigger accepted, by its part, in time order.
    pub edges: Vec<(String, Edge)>,
    /// Every part's element at the end of the run, sources and triggers aside: the voltage
    /// across it, the current through it and the power it takes.
    pub parts: Vec<Reading>,
    /// Every trigger's draw from its supply at the end of the run, amperes: its output current
    /// while Q is high, nothing while low. The supply's own current counts it once.
    pub drawn: Vec<(String, f64)>,
    /// What each trigger's model declares it leaves out, by its part.
    pub assumed: Vec<(String, String)>,
    /// The display frame the run was read at, and how many frames it took; with no frame the
    /// run is read once, at its end.
    pub frame_ns: Option<u64>,
    pub frames: u64,
}

/// One element of a part, read at the end of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// Its designator; a part of several elements adds `element k` in its model's order.
    pub part: String,
    /// From its first end to its second.
    pub volts: f64,
    /// Through it, from its first end to its second.
    pub amps: f64,
    /// Taken by it.
    pub watts: f64,
}

impl Ran {
    /// The reading of `part`'s only (or first) element.
    pub fn part(&self, part: &str) -> Option<&Reading> {
        self.parts
            .iter()
            .find(|r| r.part == part || r.part == format!("{part} element 1"))
    }

    /// The run in lines, each leading with its figure.
    pub fn lines(&self) -> Vec<String> {
        let ms = self.span_ns as f64 / 1e6;
        let mut out = Vec::new();
        if let Some((terminal, volts)) = &self.watched {
            out.push(format!("{volts:.6} V at {terminal} after {ms} ms"));
            if let Some((level, crossed)) = self.crossing {
                out.push(match crossed {
                    Some((ns, Crossing::Rising)) => {
                        format!("{ns} ns: {terminal} rises through {level} V")
                    }
                    Some((ns, Crossing::Falling)) => {
                        format!("{ns} ns: {terminal} falls through {level} V")
                    }
                    None => format!("{terminal} does not cross {level} V within {ms} ms"),
                });
            }
        }
        for (part, amps) in &self.sources {
            out.push(format!("{:.6} mA delivered by {part}", amps * 1e3));
        }
        for (part, watts, rated, bright) in &self.lamps {
            out.push(format!(
                "{watts:.6} W in {part} of its rated {rated} W · brightness {bright:.3}"
            ));
        }
        for r in &self.parts {
            out.push(format!(
                "{:.6} V, {:.6} mA, {:.6} mW in {}",
                r.volts,
                r.amps * 1e3,
                r.watts * 1e3,
                r.part
            ));
        }
        for (part, amps) in &self.drawn {
            out.push(format!(
                "{:.6} mA drawn by {part} from its supply, counted once in that supply's current",
                amps * 1e3
            ));
        }
        for (part, limits) in &self.assumed {
            out.push(format!("{part} leaves out: {limits}"));
        }
        if !self.edges.is_empty() {
            out.push(format!("{} trigger edge(s)", self.edges.len()));
        }
        for (part, edge) in &self.edges {
            let q = match edge.output {
                Some(Level::High) => "Q high",
                Some(Level::Low) => "Q low",
                None => "unpowered",
            };
            out.push(format!(
                "{} ns: {part} {q} ({:?}, sense {:.6} V)",
                edge.at_ns, edge.cause, edge.sense_volts
            ));
        }
        if let Some(frame) = self.frame_ns {
            out.push(format!(
                "read at {} frames of {} ms",
                self.frames,
                frame as f64 / 1e6
            ));
        }
        out
    }
}

/// Compile the design `sheet` holds into solve groups, `reference` as node 0, every
/// characterized part evaluated at `conditions` ([`Checked::at`]), and every trigger attached
/// to its group for [`Compiled::run_framed`].
pub fn compile(
    sheet: &Sheet,
    reference: &Terminal,
    conditions: Conditions,
) -> Result<Compiled, String> {
    let checked = Checked::at(sheet, reference, Some(conditions))?;
    assemble(sheet, reference, checked)
}

/// [`compile`], with `add` given the checked design before anything is grouped or checked: a
/// caller that models a part from elsewhere — a selected behavior model, an experiment's
/// instrument — puts it in here ([`Checked::model_part`]), so the design check and the solve
/// groups see it exactly as they see a drawn part. Such a caller solves one fixed revision of
/// the circuit, so a part whose model carries a trigger is unsupported here ([`Checked::fixed`]).
pub fn compile_with(
    sheet: &Sheet,
    reference: &Terminal,
    conditions: Conditions,
    add: impl FnOnce(&mut Checked) -> Result<(), String>,
) -> Result<Compiled, String> {
    let mut checked = Checked::at(sheet, reference, Some(conditions))?.fixed();
    add(&mut checked)?;
    assemble(sheet, reference, checked)
}

/// The checked design grouped, checked and, when nothing blocks it, built into solve groups with
/// its triggers attached.
fn assemble(sheet: &Sheet, reference: &Terminal, checked: Checked) -> Result<Compiled, String> {
    let reference_name = sheet.display(reference);

    // The part of the design that reaches the reference.
    let mut reached: BTreeSet<Node> = BTreeSet::from([0]);
    loop {
        let before = reached.len();
        for e in &checked.elements {
            if reached.contains(&e.a) || reached.contains(&e.b) {
                reached.insert(e.a);
                reached.insert(e.b);
            }
        }
        if reached.len() == before {
            break;
        }
    }
    let solvable: Vec<Element> = checked
        .elements
        .iter()
        .copied()
        .filter(|e| reached.contains(&e.a))
        .collect();
    let in_group: BTreeSet<ElementId> = solvable.iter().map(|e| e.id).collect();

    let name = |id: ElementId| {
        checked
            .map
            .part_of(id)
            .map_or_else(|| format!("element {id}"), |p| p.reference.clone())
    };
    // A part as the findings say it: its name, and a source's own value.
    let said = |id: ElementId| {
        let model = checked.elements.iter().find(|e| e.id == id).map(|e| e.model);
        match model {
            Some(Model::Voltage { volts }) => format!("{} ({volts} V)", name(id)),
            Some(Model::Current { amps }) => format!("{} ({amps} A)", name(id)),
            _ => name(id),
        }
    };

    let mut floating = Vec::new();
    let mut contradictory = Vec::new();
    let mut missing = Vec::new();
    let mut other = Vec::new();
    let mut unsolved = Vec::new();

    // Missing models first, at their pins; one on the solved circuit blocks it.
    for u in &checked.unsupported {
        let line = u.line(sheet);
        let on_group = u
            .at
            .iter()
            .filter_map(|t| checked.node(t))
            .any(|n| reached.contains(&n));
        if on_group {
            unsolved.push(format!(
                "{line}; the circuit at {reference_name} is not solved without it"
            ));
        }
        missing.push(line);
    }

    // The design check on every modelled part, said at the parts and their terminals.
    let circuit = diagnosis::Circuit {
        authority: AUTHORITY,
        parts: checked
            .elements
            .iter()
            .map(|e| diagnosis::Part::native(e.id, &name(e.id), e.a, e.b, e.model))
            .collect(),
        references: vec![0],
    };
    for f in diagnosis::check(&circuit) {
        let parts: Vec<String> = f.parts.iter().map(|&id| said(id)).collect();
        let mut at: Vec<String> = f.nets.iter().map(|&n| checked.map.at(sheet, n)).collect();
        at.dedup();
        let line = format!(
            "{} · {} · parts {} · at {}",
            f.kind.title(),
            f.text,
            if parts.is_empty() {
                "none".to_owned()
            } else {
                parts.join(", ")
            },
            if at.is_empty() {
                "no terminal".to_owned()
            } else {
                at.join("; ")
            }
        );
        if f.severity() == Severity::Error && f.parts.iter().any(|id| in_group.contains(id)) {
            unsolved.push(line.clone());
        }
        match f.kind {
            Kind::MissingReference
            | Kind::FloatingNet(_)
            | Kind::UnknownReference(_)
            | Kind::MultipleReferences => floating.push(line),
            Kind::ShortedSource | Kind::CurrentCutset | Kind::CapacitorLoop => {
                contradictory.push(line)
            }
            Kind::UnsupportedModel | Kind::OutOfDomain => missing.push(line),
            _ => other.push(line),
        }
    }

    if unsolved.is_empty() && solvable.is_empty() {
        unsolved.push(format!(
            "no modelled part reaches the reference {reference_name}"
        ));
    }
    let mut groups = Vec::new();
    if unsolved.is_empty() {
        let revision = u64::from_str_radix(&sheet.digest[..15], 16).unwrap_or(0);
        match lince_network_solver::groups(AUTHORITY, revision, &solvable, &[0]) {
            Ok(built) => groups = built,
            Err(e) => unsolved.push(format!(
                "the solver refused the circuit at {reference_name}: {e:?}"
            )),
        }
    }
    // Each trigger on the group that holds its drive, Q at its declared initial level, so the
    // drawn initial state is the one the trigger starts from. A trigger whose part reaches no
    // group was said above as floating.
    let mut triggers: Vec<Vec<Trigger>> = groups.iter().map(|_| Vec::new()).collect();
    for bound in &checked.triggers {
        let Some(index) = groups
            .iter()
            .position(|g| g.elements().iter().any(|e| e.id == bound.drive))
        else {
            continue;
        };
        match Trigger::attach(bound.clone(), &mut groups[index]) {
            Ok(trigger) => triggers[index].push(trigger),
            Err(e) => unsolved.push(format!(
                "the trigger of {} could not be attached to its group: {e:?}",
                bound.occurrence
            )),
        }
    }
    if !unsolved.is_empty() {
        groups.clear();
        triggers.clear();
    }
    let initial = groups.iter().map(Group::get_state).collect();
    let solved = groups
        .iter()
        .enumerate()
        .map(|(index, g)| {
            let parts: Vec<String> = g.elements().iter().map(|e| name(e.id)).collect();
            format!(
                "group {} · {} parts ({}) · {} unknowns · reference {reference_name}",
                index + 1,
                parts.len(),
                parts.join(", "),
                g.unknowns()
            )
        })
        .collect();
    Ok(Compiled {
        path: sheet.path.clone(),
        digest: sheet.digest.clone(),
        reference: reference_name,
        checked,
        groups,
        initial,
        triggers,
        solved,
        floating,
        contradictory,
        missing,
        other,
        unsolved,
        gaps: Vec::new(),
    })
}

impl Compiled {
    /// The compilation in one line, for the notice.
    pub fn summary(&self) -> String {
        format!(
            "compiled · {} solve group(s) at {} · {} floating, {} contradictory, {} missing, {} \
             left out of simulation{}",
            self.groups.len(),
            self.reference,
            self.floating.len(),
            self.contradictory.len(),
            self.missing.len(),
            self.checked.excluded.len(),
            if self.unsolved.is_empty() {
                String::new()
            } else {
                format!(" · not solved: {}", self.unsolved.join("; "))
            }
        )
    }

    /// The solve groups in one line, or why there are none.
    pub fn groups_line(&self) -> String {
        if self.solved.is_empty() {
            format!("no solve group · {}", self.unsolved.join("; "))
        } else {
            self.solved.join("; ")
        }
    }

    /// Every finding in one line, by kind.
    pub fn findings_line(&self) -> String {
        let mut sections = Vec::new();
        for (heading, lines) in [
            ("floating references", &self.floating),
            ("contradictory sources", &self.contradictory),
            ("missing models", &self.missing),
            ("left out of simulation", &self.checked.excluded),
            ("other findings", &self.other),
            ("model gaps", &self.gaps),
        ] {
            if !lines.is_empty() {
                sections.push(format!("{heading}: {}", lines.join("; ")));
            }
        }
        if sections.is_empty() {
            "no findings".to_owned()
        } else {
            sections.join(" · ")
        }
    }

    /// Whether an element is one of a characterized device's.
    pub fn is_device(&self, id: ElementId) -> bool {
        self.checked.devices.iter().any(|d| d.elements.contains(&id))
    }

    /// A terminal's volts as the groups stand now.
    pub fn volts(&self, terminal: &Terminal) -> Result<f64, String> {
        let node = self
            .checked
            .node(terminal)
            .ok_or("that terminal is not in the compiled design")?;
        if node == 0 {
            return Ok(0.);
        }
        let group = self.groups.iter().find(|g| g.has_node(node)).ok_or(
            "that terminal is in no solve group: no modelled part joins it to the reference",
        )?;
        group.volts(node).map_err(|e| format!("{e:?}"))
    }

    /// Refused, by name, when the design holds a trigger: `analysis` solves one fixed revision
    /// of the circuit, and a trigger's drive switches at each crossing.
    pub fn fixed(&self, analysis: &str) -> Result<(), String> {
        if self.checked.triggers.is_empty() {
            return Ok(());
        }
        let parts: Vec<&str> = self
            .checked
            .triggers
            .iter()
            .map(|t| t.occurrence.as_str())
            .collect();
        Err(format!(
            "{analysis} solves one fixed revision of the circuit, and the trigger of {} switches \
             its drive at each crossing; run the transient or Run compiled circuit instead",
            parts.join(", ")
        ))
    }

    /// Run every solve group from its drawn initial state for `span_ns`, watching `watch` and,
    /// when a level is given, its first crossing of it.
    pub fn run(
        &mut self,
        sheet: &Sheet,
        span_ns: u64,
        watch: Option<(&Terminal, Option<f64>)>,
    ) -> Result<Ran, String> {
        self.run_framed(sheet, span_ns, watch, None)
    }

    /// [`Compiled::run`], read at every `frame_ns` as a display at that rate reads it.
    ///
    /// Each group advances with its triggers attached ([`run_together`]): the solver locates the
    /// crossing each trigger watches, the drive changes on the next microstep at that instant
    /// with the capacitor's charge carried, and the opposite threshold is watched next. A frame
    /// ends a request, never a solver step, so the edges are the same instants at any frame.
    pub fn run_framed(
        &mut self,
        sheet: &Sheet,
        span_ns: u64,
        watch: Option<(&Terminal, Option<f64>)>,
        frame_ns: Option<u64>,
    ) -> Result<Ran, String> {
        if sheet.path != self.path || sheet.digest != self.digest {
            return Err(
                "the design changed since it was compiled; press Compile circuit again".to_owned(),
            );
        }
        if self.groups.is_empty() {
            return Err(format!("nothing is solved: {}", self.unsolved.join("; ")));
        }
        if span_ns > MAX_SPAN_NS {
            return Err(format!(
                "{} ms is longer than one run's {} ms",
                span_ns as f64 / 1e6,
                MAX_SPAN_NS / 1_000_000
            ));
        }
        if frame_ns == Some(0) {
            return Err("a display frame is longer than 0 s".to_owned());
        }
        for (group, state) in self.groups.iter_mut().zip(&self.initial) {
            group.set_state(state).map_err(|e| format!("{e:?}"))?;
        }
        let mut triggers = self.triggers.clone();
        let watched = match watch {
            None => None,
            Some((terminal, level)) => {
                if level.is_some_and(|l| !l.is_finite()) {
                    return Err("the crossing level must be a finite voltage".to_owned());
                }
                let node = self
                    .checked
                    .node(terminal)
                    .ok_or("the watched terminal is not in the compiled design")?;
                let index = self
                    .groups
                    .iter()
                    .position(|g| g.has_node(node))
                    .ok_or_else(|| {
                        format!(
                            "{} is in no solve group: no modelled part joins it to the reference",
                            sheet.display(terminal)
                        )
                    })?;
                Some((terminal, index, node, level))
            }
        };
        let mut crossed = None;
        let mut edges: Vec<(String, Edge)> = Vec::new();
        let frame = frame_ns.unwrap_or(span_ns.max(1));
        let mut frames = 0_u64;
        let mut at = 0_u64;
        while at < span_ns {
            at = at.saturating_add(frame).min(span_ns);
            frames += 1;
            for (index, group) in self.groups.iter_mut().enumerate() {
                let monitors: Vec<Monitor> = match watched {
                    Some((_, on, node, Some(volts))) if on == index && node != 0 => crossed
                        .is_none()
                        .then(|| Monitor::from(Threshold { node, volts }))
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                };
                let ran = run_together(&mut triggers[index], group, at, &monitors);
                let joint = ran.map_err(|e| {
                    format!(
                        "the run stopped at {} ms: {e:?}",
                        group.time_ns() as f64 / 1e6
                    )
                })?;
                if let Some(f) = joint.watched.first() {
                    crossed = Some((f.at_ns, f.edge));
                }
                for (which, edge) in joint.edges {
                    edges.push((triggers[index][which].bound().occurrence.clone(), edge));
                }
            }
        }
        edges.sort_by_key(|(_, edge)| edge.at_ns);
        // A trigger's drive and its supply's mirror are the trigger, not sources of the design:
        // the supply that feeds it delivers its output current, counted once there.
        let drives: BTreeSet<ElementId> = self
            .checked
            .triggers
            .iter()
            .flat_map(|t| [t.drive, t.mirror])
            .collect();
        let mut ran = Ran {
            span_ns,
            watched: None,
            crossing: None,
            sources: Vec::new(),
            lamps: Vec::new(),
            edges,
            parts: Vec::new(),
            drawn: Vec::new(),
            assumed: Vec::new(),
            frame_ns,
            frames,
        };
        if let Some((terminal, _, _, level)) = watched {
            ran.watched = Some((sheet.display(terminal), self.volts(terminal)?));
            ran.crossing = level.map(|l| (l, crossed));
        }
        for (index, group) in self.groups.iter().enumerate() {
            let read = |err: lince_network_solver::Error| format!("{err:?}");
            for trigger in &triggers[index] {
                ran.drawn.push((
                    trigger.bound().occurrence.clone(),
                    trigger.drawn_amps(group).map_err(read)?,
                ));
            }
            let elements = group.elements();
            // How many elements each part has here, so a part of several is read element by
            // element.
            let mut count: BTreeMap<&str, usize> = BTreeMap::new();
            for e in &elements {
                if let Some(part) = self.checked.map.part_of(e.id) {
                    *count.entry(part.reference.as_str()).or_default() += 1;
                }
            }
            let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
            for e in &elements {
                let Some(part) = self.checked.map.part_of(e.id) else {
                    continue;
                };
                let k = seen.entry(part.reference.as_str()).or_default();
                *k += 1;
                if drives.contains(&e.id) {
                    continue;
                }
                if !matches!(e.model, Model::Voltage { .. } | Model::Current { .. }) {
                    ran.parts.push(Reading {
                        part: if count[part.reference.as_str()] > 1 {
                            format!("{} element {k}", part.reference)
                        } else {
                            part.reference.clone()
                        },
                        volts: group.volts(e.a).map_err(read)? - group.volts(e.b).map_err(read)?,
                        amps: group.amps(e.id).map_err(read)?,
                        watts: group.watts(e.id).map_err(read)?,
                    });
                }
                // A device's own elements, such as a zener's breakdown source, are not sources
                // of the design.
                if self.is_device(e.id) {
                    continue;
                }
                if matches!(e.model, Model::Voltage { .. } | Model::Current { .. }) {
                    // The solver reports a source's current into its positive terminal.
                    let amps = group.amps(e.id).map_err(|err| format!("{err:?}"))?;
                    ran.sources.push((part.reference.clone(), -amps));
                } else if let Some(rated) = part.rated_watts {
                    let watts = group.watts(e.id).map_err(|err| format!("{err:?}"))?;
                    ran.lamps.push((
                        part.reference.clone(),
                        watts,
                        rated,
                        brightness(watts, rated),
                    ));
                }
            }
        }
        // What each trigger's model declares unmodelled, such as driver losses and supply aging.
        for bound in &self.checked.triggers {
            if let Some(limits) = self.checked.limits.get(&bound.occurrence) {
                ran.assumed.push((
                    bound.occurrence.clone(),
                    limits
                        .iter()
                        .map(|(k, v)| format!("{k} {v}"))
                        .collect::<Vec<_>>()
                        .join("; "),
                ));
            }
        }
        Ok(ran)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::{Edit, Seed, Session};
    use lince_ecad::kicad::SHEET_VERSION;
    use lince_ecad::kicad::sheet::SheetFile;

    /// The temperature the Castle's `Temperature` field starts at, 27 °C.
    const ROOM: Conditions = Conditions { kelvin: 300.15 };
    const PROJECT: &str = "electronics/Drawn.kicad_pro";
    const ROOT: &str = "electronics/Drawn.kicad_sch";
    const STAGE: &str = "electronics/stage.kicad_sch";
    /// The two placements of the stage sheet.
    const STAGE_A: &str = "00000000-0000-4000-8000-00000000a001";
    const STAGE_B: &str = "00000000-0000-4000-8000-00000000a002";

    /// A fresh identity, distinct per `n`.
    fn uuid(n: u32) -> String {
        format!("00000000-0000-4000-8000-{n:012x}")
    }

    /// A two-pin library symbol: pin 1 at its top, pin 2 at its bottom, 3.81 mm from its anchor.
    fn library(lib_id: &str) -> String {
        let bare = lib_id.rsplit(':').next().unwrap_or(lib_id);
        format!(
            "    (symbol \"{lib_id}\" (pin_names (hide yes)) (in_bom yes) (on_board yes)\n      \
             (property \"Reference\" \"X\" (at 2 0 0))\n      (symbol \"{bare}_1_1\"\n        \
             (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\"))\n        \
             (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\"))))\n"
        )
    }

    /// One drawn part at (`x`, 50): `top` on pin 1 and `bottom` on pin 2, each a label of its
    /// kind (`label`, `global_label`, `hierarchical_label`), with its fields and, for a reused
    /// sheet, its designator in each placement.
    struct Drawn<'a> {
        lib_id: &'a str,
        reference: &'a str,
        value: &'a str,
        x: u32,
        top: (&'a str, &'a str),
        bottom: (&'a str, &'a str),
        fields: &'a [(&'a str, &'a str)],
        annotated: &'a [(String, &'a str)],
    }

    fn draw(d: &Drawn, n: u32) -> String {
        let x = d.x;
        let mut fields = String::new();
        for (key, value) in d.fields {
            fields.push_str(&format!("    (property \"{key}\" \"{value}\" (at {x} 60 0))\n"));
        }
        let mut instances = String::new();
        if !d.annotated.is_empty() {
            instances.push_str("    (instances (project \"Drawn\"\n");
            for (path, reference) in d.annotated {
                instances.push_str(&format!(
                    "      (path \"{path}\" (reference \"{reference}\") (unit 1))\n"
                ));
            }
            instances.push_str("    ))\n");
        }
        let label = |(kind, text): (&str, &str), y: &str, k: u32| {
            format!(
                "  ({kind} \"{text}\" (shape passive) (at {x} {y} 0) (uuid \"{}\"))\n",
                uuid(n * 10 + k)
            )
        };
        format!(
            "  (symbol (lib_id \"{}\") (at {x} 50 0) (unit 1)\n    (uuid \"{}\")\n    (property \
             \"Reference\" \"{}\" (at {x} 45 0))\n    (property \"Value\" \"{}\" (at {x} 55 0))\n\
             {fields}{instances}  )\n{}{}",
            d.lib_id,
            uuid(n),
            d.reference,
            d.value,
            label(d.top, "46.19", 1),
            label(d.bottom, "53.81", 2),
        )
    }

    fn sheet_text(identity: &str, libraries: &[&str], body: &str, instances: &str) -> String {
        let libs: String = libraries.iter().map(|l| library(l)).collect();
        format!(
            "(kicad_sch (version {SHEET_VERSION}) (generator \"lince\")\n  (uuid \"{identity}\") \
             (paper \"A4\")\n  (lib_symbols\n{libs}  )\n{body}  (sheet_instances\n{instances}  \
             ))\n"
        )
    }

    fn write(session: &mut Session, path: &str, bytes: Vec<u8>) {
        let edit = Edit::Source {
            path: path.to_owned(),
            bytes,
        };
        let preview = session
            .preview(&edit)
            .unwrap_or_else(|e| panic!("{path} previews: {e}"));
        session
            .apply(preview)
            .unwrap_or_else(|e| panic!("{path} applies: {e}"));
    }

    /// A blank project, as New project starts it, and its root sheet's identity.
    fn blank() -> (Session, String) {
        let (session, _) = Session::new_project("Drawn", Seed::Sheet).expect("a blank project");
        let root = SheetFile::parse(ROOT, session.bytes_of(ROOT).expect("the root sheet"))
            .expect("the blank root reads")
            .uuid()
            .to_owned();
        (session, root)
    }

    /// The project's text variables, written through the project file as an editor saves it.
    fn variables(session: &mut Session, pairs: &[(&str, &str)]) {
        let mut project: serde_json::Value =
            serde_json::from_slice(session.bytes_of(PROJECT).expect("the project file"))
                .expect("the project file is JSON");
        let vars: serde_json::Map<String, serde_json::Value> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), serde_json::Value::from(*v)))
            .collect();
        project["text_variables"] = serde_json::Value::Object(vars);
        write(
            session,
            PROJECT,
            serde_json::to_vec_pretty(&project).expect("it writes"),
        );
    }

    /// A newly drawn design, written through the editor's whole-source route: a 5 V source
    /// (`${VIN}`) whose `Sim.Pins` puts its `+` on pin 2; one stage sheet placed twice as a
    /// divider with its upper arm `${RT}` (1k on Stage A, 3k on Stage B); an RC filter (1 kΩ and
    /// `${CF}` = 1 µF from 0 V), and a lamp rated 5 V 0.25 W behind 100 Ω.
    fn drawn() -> Session {
        let (mut session, root) = blank();
        variables(&mut session, &[("VIN", "5"), ("CF", "1u")]);
        let a = format!("/{root}/{STAGE_A}");
        let b = format!("/{root}/{STAGE_B}");

        let upper = Drawn {
            lib_id: "Lince:R",
            reference: "R1",
            value: "${RT}",
            x: 50,
            top: ("hierarchical_label", "IN"),
            bottom: ("label", "OUT"),
            fields: &[],
            annotated: &[(a.clone(), "R1"), (b.clone(), "R3")],
        };
        let lower = Drawn {
            lib_id: "Lince:R",
            reference: "R2",
            value: "1k",
            x: 70,
            top: ("label", "OUT"),
            bottom: ("global_label", "GND"),
            fields: &[],
            annotated: &[(a.clone(), "R2"), (b.clone(), "R4")],
        };
        let stage = sheet_text(
            &uuid(0x5000),
            &["Lince:R"],
            &format!("{}{}", draw(&upper, 0x510), draw(&lower, 0x520)),
            "    (path \"/\" (page \"1\"))\n",
        );
        write(&mut session, STAGE, stage.into_bytes());

        let parts = [
            Drawn {
                lib_id: "Lince:VDC",
                reference: "V1",
                value: "VDC",
                x: 30,
                top: ("global_label", "GND"),
                bottom: ("label", "VIN"),
                fields: &[
                    ("Sim.Device", "V"),
                    ("Sim.Type", "DC"),
                    ("Sim.Params", "dc=${VIN}"),
                    ("Sim.Pins", "1=- 2=+"),
                ],
                annotated: &[],
            },
            Drawn {
                lib_id: "Lince:R",
                reference: "R5",
                value: "1k",
                x: 120,
                top: ("label", "VIN"),
                bottom: ("label", "FOUT"),
                fields: &[],
                annotated: &[],
            },
            Drawn {
                lib_id: "Lince:C",
                reference: "C1",
                value: "C",
                x: 140,
                top: ("label", "FOUT"),
                bottom: ("global_label", "GND"),
                fields: &[("Sim.Device", "C"), ("Sim.Params", "c=${CF}")],
                annotated: &[],
            },
            Drawn {
                lib_id: "Lince:R",
                reference: "R6",
                value: "100",
                x: 160,
                top: ("label", "VIN"),
                bottom: ("label", "LAMP"),
                fields: &[],
                annotated: &[],
            },
            Drawn {
                lib_id: "Device:Lamp",
                reference: "LA1",
                value: "5V 0.25W",
                x: 180,
                top: ("label", "LAMP"),
                bottom: ("global_label", "GND"),
                fields: &[],
                annotated: &[],
            },
        ];
        let mut body: String = parts
            .iter()
            .enumerate()
            .map(|(i, d)| draw(d, 0x100 + 0x10 * i as u32))
            .collect();
        // The stage placed twice, its IN port on VIN, each with its own upper arm.
        for (identity, name, rt, y, n) in [
            (STAGE_A, "Stage A", "1k", 80, 0x900u32),
            (STAGE_B, "Stage B", "3k", 120, 0x910),
        ] {
            body.push_str(&format!(
                "  (sheet (at 60 {top}) (size 20 20) (uuid \"{identity}\")\n    (property \
                 \"Sheetname\" \"{name}\") (property \"Sheetfile\" \"stage.kicad_sch\")\n    \
                 (property \"RT\" \"{rt}\")\n    (pin \"IN\" passive (at 60 {y} 180) (uuid \
                 \"{}\")))\n  (label \"VIN\" (shape passive) (at 60 {y} 0) (uuid \"{}\"))\n",
                uuid(n + 1),
                uuid(n + 2),
                top = y - 5,
            ));
        }
        let instances = format!(
            "    (path \"/\" (page \"1\"))\n    (path \"/{STAGE_A}\" (page \"2\"))\n    (path \
             \"/{STAGE_B}\" (page \"3\"))\n"
        );
        let text = sheet_text(
            &root,
            &["Lince:VDC", "Lince:R", "Lince:C", "Device:Lamp"],
            &body,
            &instances,
        );
        write(&mut session, ROOT, text.into_bytes());
        session
    }

    fn terminal(sheet: &Sheet, text: &str) -> Terminal {
        sheet
            .resolve(text)
            .unwrap_or_else(|e| panic!("{text} resolves: {e}"))
    }

    /// A newly drawn hierarchy, its parameters and its pin map compile into one solve group,
    /// and the three networks the fixed benches solved — Small circuit's divider, the filter and
    /// the powered lamp — answer their closed forms on it.
    ///
    /// By hand: Stage A's divider is 5 × 1k / (1k + 1k) = 2.5 V and Stage B's 5 × 1k / (3k + 1k)
    /// = 1.25 V (a reversed source would read −2.5 V and −1.25 V); the RC rises through 2.5 V at
    /// τ ln 2 = 693 147 ns (τ = 1 kΩ × 1 µF) and stands at 5 (1 − e⁻⁵) after 5 ms; the lamp
    /// carries 5 / (100 + 100) = 25 mA, 0.0625 W of its 0.25 W, brightness 0.25; the source
    /// delivers 5/2k + 5/4k + 5/200 + (5/1k) e⁻⁵ A.
    #[test]
    fn a_drawn_hierarchy_compiles_into_solve_groups() {
        let session = drawn();
        let sheet = Sheet::of(&session).expect("the drawn design reads");
        assert_eq!(
            sheet.members(),
            vec![ROOT.to_owned(), STAGE.to_owned(), PROJECT.to_owned()],
            "the root, its sub-sheet and the project variables are the design"
        );
        let gnd = terminal(&sheet, "GND");
        let mut compiled = compile(&sheet, &gnd, ROOM).expect("it compiles");
        assert!(compiled.unsolved.is_empty(), "{:?}", compiled.unsolved);
        assert!(compiled.missing.is_empty(), "{:?}", compiled.missing);
        assert!(compiled.contradictory.is_empty(), "{:?}", compiled.contradictory);
        assert!(compiled.floating.is_empty(), "{:?}", compiled.floating);
        assert_eq!(compiled.solved.len(), 1, "{:?}", compiled.solved);
        assert!(
            compiled.solved[0].contains("R3 on Stage B"),
            "each placement is its own parts: {}",
            compiled.solved[0]
        );

        // The two placements, by the designators their instances give them.
        let out_a = terminal(&sheet, "R1.2");
        let out_b = terminal(&sheet, "R3.2");
        assert!(sheet.display(&out_b).contains("on Stage B"), "{}", sheet.display(&out_b));
        let fout = terminal(&sheet, "C1.1");
        let ran = compiled
            .run(&sheet, 5_000_000, Some((&fout, Some(2.5))))
            .expect("it runs");
        let a = compiled.volts(&out_a).expect("Stage A's output");
        let b = compiled.volts(&out_b).expect("Stage B's output");
        assert!((a - 2.5).abs() < 1e-9, "Stage A {a}");
        assert!((b - 1.25).abs() < 1e-9, "Stage B {b}");

        // The filter.
        let tau_ns = 1e3 * 1e-6 * 1e9;
        match ran.crossing {
            Some((level, Some((ns, Crossing::Rising)))) => {
                assert_eq!(level, 2.5);
                assert!(
                    (ns as f64 - tau_ns * 2_f64.ln()).abs() < 200.,
                    "crossed at {ns} ns"
                );
            }
            other => panic!("the RC should rise through 2.5 V: {other:?}"),
        }
        let settled = 5. * (1. - (-5_f64).exp());
        let (_, at_end) = ran.watched.clone().expect("the watched terminal");
        assert!((at_end - settled).abs() < 5e-4, "{at_end} against {settled}");

        // The lamp.
        let [(lamp, watts, rated, bright)] = ran.lamps.as_slice() else {
            panic!("one lamp: {:?}", ran.lamps);
        };
        assert_eq!(lamp, "LA1");
        assert!((watts - 0.0625).abs() < 1e-9, "{watts} W");
        assert_eq!(*rated, 0.25);
        assert!((bright - 0.25).abs() < 1e-6, "{bright}");

        // The source, turned round by its pin map, delivers into the design.
        let [(source, amps)] = ran.sources.as_slice() else {
            panic!("one source: {:?}", ran.sources);
        };
        assert_eq!(source, "V1");
        let by_hand = 5. / 2e3 + 5. / 4e3 + 5. / 200. + 5e-3 * (-5_f64).exp();
        assert!((amps - by_hand).abs() < 1e-6, "{amps} A against {by_hand} A");
        assert!(ran.lines()[0].starts_with("4.96"), "{:?}", ran.lines());
    }

    /// A drawn root with a second source across the first, an island no path joins to the
    /// reference, a transistor and a resistor whose parameter nothing defines: each is said at
    /// the parts as drawn, and nothing is solved while the sources contradict. Leaving the
    /// second source, the transistor and the resistor out of simulation solves the rest, the
    /// island still reported.
    #[test]
    fn floating_references_contradictory_sources_and_missing_models_are_said_at_the_parts() {
        let design = |enabled: bool| {
            let (mut session, root) = blank();
            let off: &[(&str, &str)] = if enabled { &[] } else { &[("Sim.Enable", "0")] };
            let second: Vec<(&str, &str)> = [
                ("Sim.Device", "V"),
                ("Sim.Type", "DC"),
                ("Sim.Params", "dc=3.3"),
            ]
            .into_iter()
            .chain(off.iter().copied())
            .collect();
            let npn: Vec<(&str, &str)> = [("Sim.Device", "NPN")]
                .into_iter()
                .chain(off.iter().copied())
                .collect();
            let parts = [
                Drawn {
                    lib_id: "Lince:VDC",
                    reference: "V1",
                    value: "5V",
                    x: 30,
                    top: ("label", "VIN"),
                    bottom: ("global_label", "GND"),
                    fields: &[("Sim.Device", "V"), ("Sim.Params", "dc=5")],
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:VDC",
                    reference: "V2",
                    value: "VDC",
                    x: 50,
                    top: ("label", "VIN"),
                    bottom: ("global_label", "GND"),
                    fields: &second,
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:R",
                    reference: "R1",
                    value: "1k",
                    x: 70,
                    top: ("label", "VIN"),
                    bottom: ("global_label", "GND"),
                    fields: &[],
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:R",
                    reference: "R7",
                    value: "1k",
                    x: 90,
                    top: ("label", "ISLAND_A"),
                    bottom: ("label", "ISLAND_B"),
                    fields: &[],
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:R",
                    reference: "R8",
                    value: "2k",
                    x: 110,
                    top: ("label", "ISLAND_A"),
                    bottom: ("label", "ISLAND_B"),
                    fields: &[],
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:Q",
                    reference: "Q1",
                    value: "2N3904",
                    x: 130,
                    top: ("label", "VIN"),
                    bottom: ("global_label", "GND"),
                    fields: &npn,
                    annotated: &[],
                },
                Drawn {
                    lib_id: "Lince:R",
                    reference: "R9",
                    value: "${NOPE}",
                    x: 150,
                    top: ("label", "VIN"),
                    bottom: ("global_label", "GND"),
                    fields: off,
                    annotated: &[],
                },
            ];
            let body: String = parts
                .iter()
                .enumerate()
                .map(|(i, d)| draw(d, 0x100 + 0x10 * i as u32))
                .collect();
            let text = sheet_text(
                &root,
                &["Lince:VDC", "Lince:R", "Lince:Q"],
                &body,
                "    (path \"/\" (page \"1\"))\n",
            );
            write(&mut session, ROOT, text.into_bytes());
            session
        };

        let session = design(true);
        let sheet = Sheet::of(&session).expect("it reads");
        let gnd = terminal(&sheet, "GND");
        let mut compiled = compile(&sheet, &gnd, ROOM).expect("it compiles");
        assert!(
            compiled
                .contradictory
                .iter()
                .any(|l| l.contains("V1 (5 V)") && l.contains("V2 (3.3 V)")),
            "{:?}",
            compiled.contradictory
        );
        assert!(
            compiled
                .floating
                .iter()
                .any(|l| l.contains("R7") && l.contains("R8")),
            "{:?}",
            compiled.floating
        );
        assert!(
            compiled.missing.iter().any(|l| l.starts_with("Q1")),
            "{:?}",
            compiled.missing
        );
        assert!(
            compiled
                .missing
                .iter()
                .any(|l| l.starts_with("R9") && l.contains("NOPE")),
            "{:?}",
            compiled.missing
        );
        assert!(compiled.solved.is_empty(), "nothing is solved while V1 and V2 contradict");
        assert!(
            compiled.unsolved.iter().any(|l| l.contains("shorted source")),
            "{:?}",
            compiled.unsolved
        );
        assert!(compiled.run(&sheet, 0, None).is_err());

        let session = design(false);
        let sheet = Sheet::of(&session).expect("it reads");
        let gnd = terminal(&sheet, "GND");
        let mut compiled = compile(&sheet, &gnd, ROOM).expect("it compiles");
        assert!(compiled.contradictory.is_empty(), "{:?}", compiled.contradictory);
        assert!(compiled.missing.is_empty(), "{:?}", compiled.missing);
        assert!(
            compiled
                .floating
                .iter()
                .any(|l| l.contains("R7") && l.contains("R8")),
            "the island is still said: {:?}",
            compiled.floating
        );
        assert!(
            compiled.findings_line().contains("left out of simulation: V2, Q1, R9"),
            "{}",
            compiled.findings_line()
        );
        assert_eq!(compiled.solved.len(), 1, "{}", compiled.groups_line());
        let ran = compiled.run(&sheet, 0, None).expect("it runs");
        let [(source, amps)] = ran.sources.as_slice() else {
            panic!("one source: {:?}", ran.sources);
        };
        assert_eq!(source, "V1");
        assert!((amps - 5e-3).abs() < 1e-9, "5 V across 1 kΩ: {amps} A");
    }
}
