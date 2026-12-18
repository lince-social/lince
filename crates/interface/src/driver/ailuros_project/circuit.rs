//! The **Circuit** of the open project, bound to its session (Ailuros 10, "Bind … to the
//! session. Build a sheet graph from pin anchors, junctions, labels and hierarchy. Build another
//! graph solely from occupied holes and conductive paths. Compare partitions by persistent pin
//! identity.").
//!
//! Everything here is read from the session's staged sources each time the session moves, never
//! from a fixture: the sheet from `electronics/` through [`lince_ecad::kicad::circuit`], the bench
//! from `bench/layout.json` and `bench/contacts.csv` through
//! [`lince_ailuros_project::bench::groups`]. The two graphs are compared by terminal identity
//! alone. Nothing here edits either source: a sheet edit is an [`Edit::Sheet`] through the KiCad
//! writer and a physical edit an [`Edit::Bench`] through `bench/`, both by the session's one
//! guarded journal edit.
//!
//! The sheet is also bound as a read-only [`lince_ecad::Document`] projection, cached by project
//! and session turn ([`bound`]), and the bench's [`Prototype`] and the [`wiring`] comparison are
//! derived from it. Package stays the one source: the projection is rebuilt, never edited.
//!
//! [`net_names`] is the accessor other editors read the sheet's actual net names through (the
//! firmware's wired build checks every pin against them).
//!
//! **Three graphs, read apart** (10, "After acceptance, move W1 only on the bench …"). [`inputs`]
//! compiles the bench's two simulation inputs, As drawn and As wired, with the bench's own
//! compiler, and As routed from [`copper`] when the project has a board; `Simulation inputs` says
//! where they differ. [`trace`] follows the selected terminal's discrepancy to its socket, the
//! sockets of the terminals it differs from, and the jumpers that join their strips (`Selected
//! discrepancy`). [`copper`] reads the board's physical islands alone, so `Copper comparison` is
//! a third graph independent of the sheet's wires and of the bench. None of them edits anything.
//!
//! [`Edit::Sheet`]: lince_ailuros_project::session::Edit::Sheet
//! [`Edit::Bench`]: lince_ailuros_project::session::Edit::Bench

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{Contacts, LayoutDoc, groups};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use std::cell::RefCell;

use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::{Divergence, ProjectSheet, Projection, Realized, compare};
use lince_ecad::kicad::sheet::PinId;
use lince_ecad::prototype::{self, Command, Prototype, Seat};
use lince_ecad::wiring;

use super::{Castle, group};

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";
/// The bench's two sources.
const LAYOUT: &str = "bench/layout.json";
const CONTACTS: &str = "bench/contacts.csv";

/// The project's KiCad files, by their name inside the KiCad project.
pub(crate) fn kicad_files(session: &Session) -> BTreeMap<String, Vec<u8>> {
    session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect()
}

/// The session's sheet, read and flattened as it stands now.
pub(crate) fn sheet(session: &Session) -> Result<ProjectSheet, String> {
    ProjectSheet::read(&kicad_files(session))
}

/// The sheet's actual net names: every label that names a group of terminals, a sub-sheet's local
/// label qualified by its sheet instance path. `Err` says why the project offers no net list (no
/// sheet yet, or a sheet that does not read), which a caller reports rather than treating as an
/// empty list.
pub(crate) fn net_names(session: &Session) -> Result<BTreeSet<String>, String> {
    sheet(session).map(|s| s.net_names())
}

/// The bench's two documents, or `None` when the project has no bench yet.
pub(crate) fn bench(session: &Session) -> Result<Option<(LayoutDoc, Contacts)>, String> {
    let (Some(layout), Some(contacts)) = (session.bytes_of(LAYOUT), session.bytes_of(CONTACTS))
    else {
        return Ok(None);
    };
    let layout = LayoutDoc::read(layout).map_err(|e| e.to_string())?;
    let contacts = Contacts::read(contacts).map_err(|e| e.to_string())?;
    Ok(Some((layout, contacts)))
}

/// The projected document's identity. It is never saved, so it needs no other.
const PROJECTED: lince_ecad::Id = 1;

/// The [`Prototype`] the bench states over the projected document: its holes and strips, every
/// jumper the contact table ends, and every part whose leads sit as one rigid seat (an anchor
/// lead in its hole and the rest where the footprint puts them, in one of four quarter turns).
/// A part whose leads are bent to other holes, or not all in the contact table, is not seated
/// here and is named in the second value: a rigid seat cannot state it, and the bench's own
/// groups stay the actual graph.
pub(crate) fn derive_prototype(
    projection: &Projection,
    layout: &LayoutDoc,
    contacts: &Contacts,
) -> Result<(Prototype, Vec<String>), String> {
    let document = &projection.document;
    let holes = prototype::Layout::from_groups(layout.to_holes(), layout.pitch_nm)?;
    let mut built = Prototype::on(PROJECTED, document, holes);
    for (id, wire) in layout.to_jumpers(contacts).map_err(|e| e.to_string())? {
        let revision = built.revision();
        built.accept(document, revision, &Command::Attach { id, wire })?;
    }
    let mut bent = Vec::new();
    for (&instance, placed) in &document.design().instances {
        let part = &document.design().parts[&placed.part];
        // Where the contact table puts each lead of this occurrence, by terminal.
        let wanted: BTreeMap<lince_ecad::Id, &str> = part
            .terminals
            .iter()
            .filter_map(|(&terminal, t)| {
                contacts
                    .socket_of(&placed.label, &t.pin)
                    .map(|socket| (terminal, socket))
            })
            .collect();
        let Some((&anchor, &hole)) = wanted.iter().next() else {
            continue;
        };
        let mut seated = false;
        for quarter_turns in 0..4 {
            let mut trial = built.clone();
            let pose = Seat {
                anchor_terminal: anchor,
                anchor_hole: hole.to_owned(),
                quarter_turns,
            };
            let revision = trial.revision();
            if trial
                .accept(document, revision, &Command::Seat { instance, pose })
                .is_err()
            {
                continue;
            }
            let Ok(topology) = trial.topology(document) else {
                continue;
            };
            let agrees = part.terminals.keys().all(|&terminal| {
                let at = topology
                    .pin_hole
                    .get(&lince_ecad::Pin { instance, terminal })
                    .map(String::as_str);
                at == wanted.get(&terminal).copied()
            });
            if agrees {
                built = trial;
                seated = true;
                break;
            }
        }
        if !seated {
            bent.push(placed.label.clone());
        }
    }
    Ok((built, bent))
}

/// The circuit of one session as it stands: the intended graph, its projection as a
/// [`lince_ecad::Document`] with the prototype and wiring derived from it, the actual graph when a
/// bench exists, and every terminal whose group differs.
pub(crate) struct Circuit {
    pub(crate) sheet: ProjectSheet,
    /// The read-only projection, or why the sheet does not project (a symbol with no footprint,
    /// a library the tables do not name).
    pub(crate) projection: Result<Projection, String>,
    /// The prototype and the parts it cannot seat rigidly, when a bench and a projection exist.
    pub(crate) prototype: Option<Result<(Prototype, Vec<String>), String>>,
    /// The wiring comparison over the projection and the prototype.
    pub(crate) wiring: Option<Result<wiring::Comparison, String>>,
    pub(crate) realized: Option<Realized>,
    pub(crate) divergences: Vec<Divergence>,
}

/// Bind the session's sheet and bench, project the sheet, derive the prototype and the wiring
/// from the projection, and compare the two graphs.
pub(crate) fn bind(session: &Session) -> Result<Circuit, String> {
    let files = kicad_files(session);
    let sheet = ProjectSheet::read(&files)?;
    let projection = sheet.project(&files, PROJECTED);
    let bench = bench(session)?;
    let realized = bench
        .as_ref()
        .map(|(layout, contacts)| sheet.realized(&groups(layout, contacts)));
    let prototype = match (&bench, &projection) {
        (Some((layout, contacts)), Ok(projected)) => {
            Some(derive_prototype(projected, layout, contacts))
        }
        _ => None,
    };
    let wiring = match (&prototype, &projection) {
        (Some(Ok((built, _))), Ok(projected)) => Some(wiring::Comparison::inspect(
            &projected.document,
            built,
            true,
        )),
        _ => None,
    };
    let divergences = realized
        .as_ref()
        .map(|r| compare(&sheet.intended(), &r.groups))
        .unwrap_or_default();
    Ok(Circuit {
        sheet,
        projection,
        prototype,
        wiring,
        realized,
        divergences,
    })
}

/// A bound circuit under its project and session turn.
type Cached = ((String, u64), Rc<Result<Circuit, String>>);

thread_local! {
    /// The last circuit bound, by project and session turn: rebuilt when the session moves, never
    /// edited. Edits go only through `Edit::Sheet` and `Edit::Bench`.
    static BOUND: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// The session's circuit at `turn`, from the cache when the session has not moved since.
pub(crate) fn bound(project: &str, turn: u64, session: &Session) -> Rc<Result<Circuit, String>> {
    let key = (project.to_owned(), turn);
    BOUND.with(|cell| {
        if let Some((at, circuit)) = cell.borrow().as_ref()
            && *at == key
        {
            return circuit.clone();
        }
        let circuit = Rc::new(bind(session));
        *cell.borrow_mut() = Some((key, circuit.clone()));
        circuit
    })
}

impl Circuit {
    /// The sheet's groups as a builder reads them: `SENSE: J1.2, R1.2, R2.1`.
    fn intended_text(&self) -> String {
        let graph = self.sheet.graph();
        let mut parts: Vec<String> = graph
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let name = graph
                    .net_names
                    .get(&i)
                    .map(|n| n.iter().cloned().collect::<Vec<_>>().join(" = "))
                    .unwrap_or_else(|| "unnamed".to_owned());
                format!("{name}: {}", self.names(g).join(", "))
            })
            .collect();
        if !graph.dangling.is_empty() {
            parts.push(format!(
                "on no wire: {}",
                self.names(&graph.dangling.iter().cloned().collect()).join(", ")
            ));
        }
        if parts.is_empty() {
            parts.push("no terminals yet".to_owned());
        }
        parts.join(" · ")
    }

    /// The bench's groups, resolved to sheet terminals.
    fn realized_text(&self) -> String {
        let Some(realized) = &self.realized else {
            return "no bench yet: add bench/layout.json and bench/contacts.csv".to_owned();
        };
        let mut parts: Vec<String> = realized
            .groups
            .iter()
            .map(|g| format!("{{{}}}", self.names(g).join(", ")))
            .collect();
        parts.extend(realized.unknown.iter().cloned());
        if parts.is_empty() {
            parts.push("no lead is seated".to_owned());
        }
        parts.join(" · ")
    }

    /// Every divergence, by terminal.
    pub(crate) fn comparison_text(&self) -> String {
        if self.realized.is_none() {
            return "not compared: the project has no bench".to_owned();
        }
        if self.divergences.is_empty() {
            return "the bench agrees with the sheet".to_owned();
        }
        let label = |p| self.sheet.label(p).unwrap_or_else(|| "a sheet port".to_owned());
        let mut out = vec![format!("{} terminal(s) differ", self.divergences.len())];
        for d in &self.divergences {
            let mut said = label(&d.pin);
            if !d.seated {
                said.push_str(" is in no hole");
            }
            if !d.joined.is_empty() {
                said.push_str(&format!(" also touches {}", self.names(&d.joined).join(", ")));
            }
            if !d.left.is_empty() {
                said.push_str(&format!(" misses {}", self.names(&d.left).join(", ")));
            }
            out.push(said);
        }
        out.join(" · ")
    }

    /// The projection, the prototype derived from it and the wiring comparison over both.
    pub(crate) fn projection_text(&self) -> String {
        let projected = match &self.projection {
            Ok(p) => p,
            Err(why) => return format!("the sheet does not project: {why}"),
        };
        let design = projected.document.design();
        let mut out = vec![format!(
            "{} part(s) · {} occurrence(s) · {} net(s)",
            design.parts.len(),
            design.instances.len(),
            design.nets.len()
        )];
        match &self.prototype {
            None => out.push("no prototype: the project has no bench".to_owned()),
            Some(Err(why)) => out.push(format!("no prototype: {why}")),
            Some(Ok((built, bent))) => {
                out.push(format!("{} part(s) seated rigidly", built.seats().len()));
                if !bent.is_empty() {
                    out.push(format!(
                        "bent leads, read from the bench groups only: {}",
                        bent.join(", ")
                    ));
                }
            }
        }
        match &self.wiring {
            Some(Ok(c)) if c.findings.is_empty() => out.push("wiring agrees".to_owned()),
            Some(Ok(c)) => out.push(format!(
                "wiring: {}",
                c.findings
                    .iter()
                    .map(|f| format!("{:?} at {} place(s)", f.kind, f.locations.len()))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Some(Err(why)) => out.push(format!("wiring unavailable: {why}")),
            None => {}
        }
        out.join(" · ")
    }

    /// Terminals as a builder reads them, in reading order.
    pub(crate) fn names(&self, pins: &BTreeSet<lince_ecad::kicad::sheet::PinId>) -> Vec<String> {
        let mut out: Vec<String> = pins
            .iter()
            .map(|p| {
                self.sheet
                    .label(p)
                    .unwrap_or_else(|| format!("port {}", p.number))
            })
            .collect();
        out.sort();
        out
    }
}

/// What the Protoboard marks while one terminal is selected (10, "Selecting a terminal highlights
/// its intended net and actual strip separately"). The two sets are read apart and never merged:
/// a hole in one and not the other is where the bench and the sheet disagree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Highlight {
    /// The actual strip: every hole electrically joined to the terminal's lead, through its own
    /// conductive group and every group a jumper joins to it. Empty when the lead sits in no hole.
    pub(crate) strip: Vec<String>,
    /// The intended net: the lead hole of every other terminal the sheet puts on the terminal's
    /// net, as (`REF.PIN`, hole). A terminal whose lead sits in no hole has no hole to mark.
    pub(crate) net: Vec<(String, String)>,
}

/// [`Highlight`] of `terminal`, read from the session's sheet and bench as they stand.
pub(crate) fn highlight(session: &Session, terminal: &PinId) -> Result<Highlight, String> {
    let sheet = sheet(session)?;
    let (layout, contacts) = bench(session)?.ok_or("the project has no bench to mark")?;
    highlight_in(&sheet, &layout, &contacts, terminal)
}

/// [`highlight`] over one sheet, board layout and contact table.
fn highlight_in(
    sheet: &ProjectSheet,
    layout: &LayoutDoc,
    contacts: &Contacts,
    terminal: &PinId,
) -> Result<Highlight, String> {
    let split = |pin: &PinId| -> Result<(String, String), String> {
        let label = sheet
            .label(pin)
            .ok_or("a sub-sheet port has no lead on the bench")?;
        let reference = sheet
            .reference(pin)
            .ok_or("a sub-sheet port has no lead on the bench")?;
        let number = label[reference.len() + 1..].to_owned();
        Ok((reference, number))
    };
    // Conductive groups joined by jumpers: one root per electrically joined set of holes.
    let mut parent: BTreeMap<String, String> = layout
        .holes
        .values()
        .map(|h| (h.group.clone(), h.group.clone()))
        .collect();
    fn root(parent: &BTreeMap<String, String>, mut of: String) -> String {
        while let Some(next) = parent.get(&of) {
            if *next == of {
                break;
            }
            of = next.clone();
        }
        of
    }
    let group_of = |hole: &str| layout.holes.get(hole).map(|h| h.group.clone());
    for part in layout.jumper_parts() {
        let Ok(ends) = contacts.ends_of(part) else {
            continue;
        };
        if let (Some(a), Some(b)) = (group_of(ends[0].as_str()), group_of(ends[1].as_str())) {
            let (a, b) = (root(&parent, a), root(&parent, b));
            if a != b {
                parent.insert(a, b);
            }
        }
    }
    let (reference, number) = split(terminal)?;
    let strip = match contacts.socket_of(&reference, &number).and_then(group_of) {
        None => Vec::new(),
        Some(group) => {
            let joined = root(&parent, group);
            layout
                .holes
                .iter()
                .filter(|(_, h)| root(&parent, h.group.clone()) == joined)
                .map(|(name, _)| name.clone())
                .collect()
        }
    };
    let graph = sheet.graph();
    let mut net = Vec::new();
    if let Some(i) = graph.group_of(terminal) {
        for other in graph.groups[i].iter().filter(|p| *p != terminal) {
            let Ok((reference, number)) = split(other) else {
                continue;
            };
            if let Some(hole) = contacts.socket_of(&reference, &number) {
                net.push((format!("{reference}.{number}"), hole.to_owned()));
            }
        }
    }
    net.sort();
    Ok(Highlight { strip, net })
}

/// The groups the project's routed copper joins, by sheet terminal (10, "In Custom compare a third
/// independent graph extracted from copper"): every physical island of the board named after the
/// root sheet, each pad answered to its sheet terminal through its placement's `(path ...)`. Read
/// from copper contact alone, never from the sheet's wires or the bench. `None` when the project
/// has no board.
pub(crate) fn copper(
    session: &Session,
    sheet: &ProjectSheet,
) -> Result<Option<Vec<BTreeSet<PinId>>>, String> {
    let Some(name) = sheet
        .root()
        .strip_suffix(".kicad_sch")
        .map(|stem| format!("{stem}.kicad_pcb"))
    else {
        return Ok(None);
    };
    let Some(bytes) = session.bytes_of(&format!("{ELECTRONICS}{name}")) else {
        return Ok(None);
    };
    let board = BoardFile::parse(&name, bytes)?;
    let mut groups: Vec<BTreeSet<PinId>> = board
        .islands()?
        .into_iter()
        .map(|island| {
            island
                .pads
                .into_iter()
                .filter_map(|pad| board.cross_probe(pad))
                .collect::<BTreeSet<PinId>>()
        })
        .filter(|group| !group.is_empty())
        .collect();
    groups.sort_by(|a, b| a.iter().next().cmp(&b.iter().next()));
    Ok(Some(groups))
}

/// Every terminal whose company differs between two partitions of `REF.PIN` labels, sorted: a
/// terminal in no group of one keeps no company there.
fn differing(a: &[BTreeSet<String>], b: &[BTreeSet<String>]) -> Vec<String> {
    let company = |groups: &[BTreeSet<String>], terminal: &String| -> BTreeSet<String> {
        groups
            .iter()
            .find(|g| g.contains(terminal))
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([terminal.clone()]))
    };
    let every: BTreeSet<&String> = a.iter().chain(b).flatten().collect();
    every
        .into_iter()
        .filter(|t| company(a, t) != company(b, t))
        .cloned()
        .collect()
}

/// The bench's simulation inputs for this session (13, "Select **As drawn** from the sheet or
/// **As wired** from the bench"), each compiled by the bench's own compiler,
/// [`lince_ailuros_project::bench::compile`]: As drawn from the sheet's groups, As wired from the
/// layout and the contact table, mistakes included, and As routed from the copper when the
/// project has a board.
pub(crate) struct Inputs {
    pub(crate) drawn: lince_ailuros_project::bench::Compiled,
    pub(crate) wired: lince_ailuros_project::bench::Compiled,
    pub(crate) routed: Option<lince_ailuros_project::bench::Compiled>,
}

/// [`Inputs`] of `session`, whose bound circuit is `circuit`.
///
/// Each resistor's value is read from its symbol's `Value` by
/// [`crate::driver::experiment::circuit::declared`], the reader the experiment's own compilation
/// uses; a part it gives no resistance stays unmodelled and is listed by the compiler at its
/// terminals. No reference is named: the inputs are compared by their groups, and a run names its
/// reference itself.
pub(crate) fn inputs(session: &Session, circuit: &Circuit) -> Result<Inputs, String> {
    use crate::driver::experiment::circuit::{Declared, declared};
    use lince_ailuros_project::bench::{Partitions, Selected, Which, compile};

    let (layout, contacts) =
        bench(session)?.ok_or("the project has no bench, so there is no As wired input")?;
    let revision = lince_ailuros_project::RevisionId(format!("draft {}", session.generation()));
    let labelled = |groups: &[BTreeSet<PinId>]| -> Vec<BTreeSet<String>> {
        groups
            .iter()
            .map(|g| circuit.names(g).into_iter().collect())
            .collect()
    };
    let drawn = Partitions {
        revision: revision.clone(),
        groups: labelled(&circuit.sheet.intended()),
    };
    let routed = copper(session, &circuit.sheet)?.map(|groups| Partitions {
        revision: revision.clone(),
        groups: labelled(&groups),
    });
    let mut values = BTreeMap::new();
    if let Ok(projected) = &circuit.projection {
        let design = projected.document.design();
        for placed in design.instances.values() {
            let Some(part) = design.parts.get(&placed.part) else {
                continue;
            };
            if let Declared::Native(lince_network_solver::Model::Resistor { ohms, .. }) =
                declared(&part.symbol, placed.value())
            {
                values.insert(
                    placed.label.clone(),
                    lince_ailuros_project::objects::Quantity {
                        value: ohms,
                        unit: "Ω".to_owned(),
                        text: placed.value().unwrap_or_default().to_owned(),
                    },
                );
            }
        }
    }
    let run = |which: Which, routed: Option<&Partitions>| {
        let selected = Selected {
            which,
            revision: revision.clone(),
            probe_loading: None,
            assumptions: Vec::new(),
        };
        compile(which, &layout, &contacts, &drawn, routed, &values, None, selected)
            .map_err(|e| format!("{which}: {e}"))
    };
    Ok(Inputs {
        drawn: run(Which::AsDrawn, None)?,
        wired: run(Which::AsWired, None)?,
        routed: routed
            .as_ref()
            .map(|r| run(Which::AsRouted, Some(r)))
            .transpose()?,
    })
}

impl Inputs {
    /// The inputs side by side, and where they differ, as a builder reads them.
    pub(crate) fn text(&self) -> String {
        let one = |c: &lince_ailuros_project::bench::Compiled| {
            let unmodelled: Vec<&str> = c.unresolved.iter().map(|f| f.text.as_str()).collect();
            format!(
                "{} · {} group(s) · {} element(s){}",
                c.selected.which,
                c.groups.len(),
                c.elements.len(),
                if unmodelled.is_empty() {
                    String::new()
                } else {
                    format!(" · unmodelled: {}", unmodelled.join("; "))
                }
            )
        };
        let against = |a: &lince_ailuros_project::bench::Compiled,
                       b: &lince_ailuros_project::bench::Compiled| {
            let at = differing(&a.groups, &b.groups);
            format!(
                "{} against {}: {}",
                b.selected.which,
                a.selected.which,
                if at.is_empty() {
                    "the same groups".to_owned()
                } else {
                    format!("differ at {}", at.join(", "))
                }
            )
        };
        let mut out = vec![
            one(&self.drawn),
            one(&self.wired),
            against(&self.drawn, &self.wired),
        ];
        match &self.routed {
            Some(routed) => {
                out.push(one(routed));
                out.push(against(&self.drawn, routed));
                out.push(against(&self.wired, routed));
            }
            None => out.push("As routed: the project has no board".to_owned()),
        }
        out.join(" · ")
    }
}

/// A discrepancy at `pin` traced to the bench (10, "trace a selected discrepancy to both
/// sockets"): the socket of the selected terminal's lead, the socket of every terminal the bench
/// joins it to and the sheet does not, the socket of every terminal the sheet joins it to and the
/// bench does not, and the jumpers that join its strips. Read only: nothing is repaired.
pub(crate) fn trace(session: &Session, circuit: &Circuit, pin: &PinId) -> Result<String, String> {
    let (layout, contacts) =
        bench(session)?.ok_or("the project has no bench, so no lead sits in a socket")?;
    let name = |p: &PinId| {
        circuit
            .sheet
            .label(p)
            .unwrap_or_else(|| format!("port {}", p.number))
    };
    let socket = |label: &str| -> Option<String> {
        let (part, number) = label.split_once('.')?;
        contacts.socket_of(part, number).map(str::to_owned)
    };
    let at = |p: &PinId| {
        let label = name(p);
        match socket(&label) {
            Some(hole) => format!("{label} at {hole}"),
            None => format!("{label} in no hole"),
        }
    };
    let Some(found) = circuit.divergences.iter().find(|d| &d.pin == pin) else {
        return Ok(format!(
            "{} · no discrepancy: the bench joins it as the sheet does",
            at(pin)
        ));
    };
    // In reading order, as a builder reads the terminals.
    let list = |pins: &BTreeSet<PinId>| {
        let mut each: Vec<String> = pins.iter().map(at).collect();
        each.sort();
        each.join(", ")
    };
    let mut out = vec![at(pin)];
    if !found.joined.is_empty() {
        out.push(format!("joined on the bench to {}", list(&found.joined)));
    }
    if !found.left.is_empty() {
        out.push(format!("apart on the bench from {}", list(&found.left)));
    }
    // The strips the selected lead and the terminals it is wrongly joined to sit on, and every
    // jumper with both ends on two of them: the path the short takes.
    let strip = |label: &str| {
        socket(label).and_then(|hole| layout.holes.get(&hole).map(|h| h.group.clone()))
    };
    let strips: BTreeSet<String> = std::iter::once(pin)
        .chain(&found.joined)
        .filter_map(|p| strip(&name(p)))
        .collect();
    let mut through = Vec::new();
    for part in layout.jumper_parts() {
        let Ok([a, b]) = contacts.ends_of(part) else {
            continue;
        };
        let ends = (
            layout.holes.get(&a).map(|h| &h.group),
            layout.holes.get(&b).map(|h| &h.group),
        );
        if let (Some(x), Some(y)) = ends
            && x != y
            && strips.contains(x)
            && strips.contains(y)
        {
            through.push(format!("{part} {a}–{b}"));
        }
    }
    if !through.is_empty() {
        out.push(format!("through {}", through.join(", ")));
    }
    Ok(out.join(" · "))
}

/// The copper's groups against the sheet's and the bench's, by terminal identity.
pub(crate) fn copper_text(session: &Session, circuit: &Circuit) -> String {
    let groups = match copper(session, &circuit.sheet) {
        Ok(Some(groups)) => groups,
        Ok(None) => return "no board: the project has no copper to extract".to_owned(),
        Err(why) => return format!("the copper does not read: {why}"),
    };
    let differs = |other: &[BTreeSet<PinId>]| {
        let found = compare(other, &groups);
        if found.is_empty() {
            "agrees".to_owned()
        } else {
            let mut at: Vec<String> = found
                .iter()
                .map(|d| {
                    circuit
                        .sheet
                        .label(&d.pin)
                        .unwrap_or_else(|| format!("port {}", d.pin.number))
                })
                .collect();
            at.sort();
            format!("differs at {}", at.join(", "))
        }
    };
    let mut out = vec![
        format!("{} copper island(s) reach a terminal", groups.len()),
        format!("against the sheet: {}", differs(&circuit.sheet.intended())),
    ];
    if let Some(realized) = &circuit.realized {
        out.push(format!("against the bench: {}", differs(&realized.groups)));
    }
    out.join(" · ")
}

/// The Circuit group: the sheet's nets, its groups, the bench's groups and their comparison.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Circuit");
    {
        let v = view.clone();
        look::status(w, section, "Sheet nets", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            Arc::from(match net_names(&session) {
                Ok(names) if names.is_empty() => "no labelled net yet".to_owned(),
                Ok(names) => names.into_iter().collect::<Vec<_>>().join(", "),
                Err(why) => format!("no net list: {why}"),
            })
        });
    }
    type Line = fn(&Circuit) -> String;
    let lines: [(&str, Line); 4] = [
        ("Sheet groups", Circuit::intended_text),
        ("Projected circuit", Circuit::projection_text),
        ("Bench groups", Circuit::realized_text),
        ("Sheet against bench", Circuit::comparison_text),
    ];
    for (name, line) in lines {
        let v = view.clone();
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let turn = w.get(shared.turn);
            let session = shared.session.borrow();
            let circuit = bound(&shared.project.0, turn, &session);
            Arc::from(match &*circuit {
                Ok(circuit) => line(circuit),
                Err(why) => format!("unavailable: {why}"),
            })
        });
    }

    // The simulation inputs, the copper and one selected discrepancy, all read from the session
    // and none of them an edit (10, "After acceptance, move W1 only on the bench …").
    type Read = fn(&Session, &Circuit) -> String;
    let reads: [(&str, Read); 2] = [
        ("Simulation inputs", |session, circuit| match inputs(session, circuit) {
            Ok(inputs) => inputs.text(),
            Err(why) => format!("not compiled: {why}"),
        }),
        ("Copper comparison", copper_text),
    ];
    for (name, read) in reads {
        let v = view.clone();
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let turn = w.get(shared.turn);
            let session = shared.session.borrow();
            let circuit = bound(&shared.project.0, turn, &session);
            Arc::from(match &*circuit {
                Ok(circuit) => read(&session, circuit),
                Err(why) => format!("unavailable: {why}"),
            })
        });
    }
    let v = view.clone();
    look::status(w, section, "Selected discrepancy", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let turn = w.get(shared.turn);
        let Some(object) = shared.selected() else {
            return Arc::from("no terminal selected · press Select sheet terminal");
        };
        let session = shared.session.borrow();
        let pin = match super::sheet::terminal_of(&session, &object) {
            Ok(pin) => pin,
            Err(why) => return Arc::from(format!("no terminal: {why}")),
        };
        let circuit = bound(&shared.project.0, turn, &session);
        Arc::from(match &*circuit {
            Ok(circuit) => {
                trace(&session, circuit, &pin).unwrap_or_else(|why| format!("not traced: {why}"))
            }
            Err(why) => format!("unavailable: {why}"),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;

    /// The divider the plan publishes, opened as a builder opens it.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
    );

    /// The session's sheet answers with its three labelled nets, read from the archive's own
    /// `electronics/divider.kicad_sch`; with no `bench/layout.json` the bench is not compared,
    /// and that is said rather than shown as agreement.
    #[test]
    fn the_session_offers_its_sheets_actual_net_names() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let names = net_names(&session).expect("a net list");
        assert_eq!(
            names,
            ["RET", "SENSE", "VIN"]
                .into_iter()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        );
        let circuit = bind(&session).expect("the circuit binds");
        assert!(circuit.realized.is_none(), "the archive carries no bench layout");
        assert_eq!(
            circuit.comparison_text(),
            "not compared: the project has no bench"
        );
        assert!(
            circuit.intended_text().contains("SENSE: J1.2, R1.2, R2.1"),
            "{}",
            circuit.intended_text()
        );

        // The projection is bound with the sheet; with no bench there is nothing to derive.
        let projected = circuit.projection.as_ref().expect("the sheet projects");
        assert_eq!(projected.document.design().nets.len(), 3);
        assert!(circuit.prototype.is_none() && circuit.wiring.is_none());
        assert_eq!(
            circuit.projection_text(),
            "2 part(s) · 3 occurrence(s) · 3 net(s) · no prototype: the project has no bench"
        );

        // One turn binds once; the next turn binds afresh.
        let first = bound("divider", 7, &session);
        assert!(Rc::ptr_eq(&first, &bound("divider", 7, &session)));
        assert!(!Rc::ptr_eq(&first, &bound("divider", 8, &session)));
    }

    /// The prototype is derived from the projection: on a strip board holding the archive's own
    /// contact table, J1's three straight leads in A1 to A3 seat as one rigid part, R1 and R2
    /// (surface lands whose leads the table bends to B1/B6 and D2/D7) are named rather than
    /// seated, both jumpers are attached, and the wiring comparison reads the result.
    #[test]
    fn the_prototype_and_wiring_are_derived_from_the_projection() {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let files = kicad_files(&session);
        let projection = ProjectSheet::read(&files)
            .and_then(|s| s.project(&files, PROJECTED))
            .expect("the sheet projects");
        let contacts = Contacts::read(session.bytes_of(CONTACTS).expect("contacts.csv"))
            .expect("the contact table reads");
        let mut layout =
            LayoutDoc::strips("test-strip", 10, "ABCDE", 2_540_000).expect("a strip board");
        for (id, part) in [(1, "W1"), (2, "W2")] {
            layout
                .define_jumper(
                    id,
                    lince_ailuros_project::bench::JumperDoc {
                        part: part.to_owned(),
                        bends: Vec::new(),
                        rgb: [200, 40, 40],
                    },
                )
                .expect("a jumper");
        }
        let (built, bent) =
            derive_prototype(&projection, &layout, &contacts).expect("the prototype derives");
        let design = projection.document.design();
        let seated: Vec<&str> = built
            .seats()
            .keys()
            .map(|i| design.instances[i].label.as_str())
            .collect();
        assert_eq!(seated, ["J1"]);
        assert_eq!(bent, ["R1", "R2"]);
        let topology = built.topology(&projection.document).expect("a topology");
        let j1: BTreeSet<&str> = topology
            .pin_hole
            .iter()
            .filter(|(pin, _)| design.instances[&pin.instance].label == "J1")
            .map(|(_, hole)| hole.as_str())
            .collect();
        assert_eq!(j1, BTreeSet::from(["A1", "A2", "A3"]));
        wiring::Comparison::inspect(&projection.document, &built, true)
            .expect("the wiring comparison reads the derived prototype");
    }

    /// The divider drawn on a blank sheet (R1.2 wired to R2.1) over a strip board: with R2.1's
    /// lead in row 2 the strip and the net agree; with it moved to row 4 the net marks B4, which
    /// the strip of R1.2 does not hold, and the strip no longer reaches R2.1.
    #[test]
    fn the_strip_and_the_net_differ_at_a_lead_on_the_wrong_row() {
        use lince_ailuros_project::session::{Edit, Seed};
        use lince_ecad::kicad::Identities;
        use lince_ecad::kicad::component::LibraryFiles;
        use lince_ecad::kicad::edit::{Change, Edit as Kicad, Target};

        const R: &str = r#"(symbol "R_Mark" (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
  (symbol "R_Mark_1_1"
    (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))"#;
        let (mut session, _) = Session::new_project("Marks", Seed::Sheet).unwrap();
        let run = |session: &mut Session, edit: Kicad| {
            let preview = session.preview(&Edit::Sheet(edit)).unwrap();
            session.apply(preview).unwrap();
        };
        let library = LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .unwrap();
        run(
            &mut session,
            Kicad {
                file: library.symbols.clone(),
                target: Target::Root,
                change: Change::CopyLibrarySymbol {
                    definition: R.to_owned(),
                    name: "R_Mark".to_owned(),
                    footprint: "Ailuros:R_Mark".to_owned(),
                },
            },
        );
        let mut ids = Identities::seeded("marks");
        for (reference, x) in [("R1", 50_800_000), ("R2", 76_200_000)] {
            let at = [x, 50_800_000];
            let lib_id = "Ailuros:R_Mark";
            let edit = super::super::sheet::place(&session, lib_id, reference, "10k", at, &mut ids);
            let edit = edit.unwrap();
            run(&mut session, edit);
        }
        let wire = super::super::sheet::connect(&session, "R1.2", "R2.1", &mut ids).unwrap();
        run(&mut session, wire);

        let sheet = sheet(&session).unwrap();
        let r1_2 = sheet.terminal("R1.2").unwrap().clone();
        let layout = LayoutDoc::strips("marks", 5, "ABCDE", 2_540_000).unwrap();
        let row = |n: u32| -> Vec<String> { "ABCDE".chars().map(|c| format!("{c}{n}")).collect() };
        let contacts = |r2_1: &str| {
            Contacts::read(
                format!("part,pin,socket\nR1,1,A1\nR1,2,A2\nR2,1,{r2_1}\nR2,2,C3\n").as_bytes(),
            )
            .unwrap()
        };

        let right = highlight_in(&sheet, &layout, &contacts("B2"), &r1_2).unwrap();
        assert_eq!(right.strip, row(2));
        assert_eq!(right.net, [("R2.1".to_owned(), "B2".to_owned())]);

        let wrong = highlight_in(&sheet, &layout, &contacts("B4"), &r1_2).unwrap();
        assert_eq!(wrong.strip, row(2), "the strip is where R1.2's lead is");
        assert_eq!(wrong.net, [("R2.1".to_owned(), "B4".to_owned())]);
        assert!(
            !wrong.strip.contains(&"B4".to_owned()),
            "the miswired lead is marked by the net and not by the strip"
        );
    }

    /// 10, "After acceptance, move W1 only on the bench. Compare the resulting two simulation
    /// inputs and trace a selected discrepancy to both sockets. In Custom compare a third
    /// independent graph extracted from copper." The published divider keeps J1, R1 and R2 and
    /// loses every wire, junction and label; its own contact table goes on a seven-row strip
    /// board, and the proposed sheet is accepted. W1 then moves from C6 to E3 on the bench alone:
    /// the sheet's bytes do not change, the As wired input differs from As drawn at exactly the
    /// five SENSE and RET terminals, J1.2's short is traced to its socket, the sockets of the
    /// terminals it is wrongly joined to and the jumpers that join them, and the copper of the
    /// archive's board, read on its own, keeps the sheet's three groups.
    #[test]
    fn after_acceptance_w1_moves_only_on_the_bench() {
        use lince_ailuros_project::bench::{Command as Bench, JumperDoc, Surface};
        use lince_ailuros_project::objects::Discipline;
        use lince_ailuros_project::session::Edit;
        use lince_ecad::kicad::Identities;
        use lince_ecad::kicad::edit::{Change, Edit as Kicad, Target};
        use lince_ecad::kicad::sheet::SheetFile;

        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        session.install_writer(Discipline::Bench, super::super::bench::writer);
        let apply = |session: &mut Session, edit: Edit| {
            let preview = session.preview(&edit).unwrap();
            session.apply(preview).unwrap();
        };

        // Parts first: the sheet keeps its symbols and loses every connection it draws.
        let name = "divider.kicad_sch";
        let path = format!("{ELECTRONICS}{name}");
        let file = SheetFile::parse(name, session.bytes_of(&path).unwrap()).unwrap();
        let remove = |target: Target, change: Change| {
            Edit::Sheet(Kicad {
                file: name.to_owned(),
                target,
                change,
            })
        };
        let mut bare = Vec::new();
        for wire in file.wires() {
            let uuid = wire.uuid.clone();
            bare.push(remove(Target::Wire { uuid }, Change::RemoveWire));
        }
        for junction in file.junctions() {
            let uuid = junction.uuid.clone();
            bare.push(remove(Target::Junction { uuid }, Change::RemoveJunction));
        }
        for label in file.labels() {
            let uuid = label.uuid.clone();
            bare.push(remove(Target::Label { uuid }, Change::RemoveLabel));
        }
        apply(&mut session, Edit::Batch(bare));
        assert!(sheet(&session).unwrap().intended().is_empty(), "no connection is drawn");

        // The archive's contact table on a strip board: A to E of a row are one strip.
        let mut board = Vec::new();
        for row in 1..=7_i64 {
            for (column, letter) in "ABCDE".chars().enumerate() {
                board.push(Edit::Bench(Bench::DefineHole {
                    name: format!("{letter}{row}"),
                    group: format!("row{row}"),
                    at: [column as i64 * 2_540_000, (row - 1) * 2_540_000],
                    surface: Surface::Breadboard,
                }));
            }
        }
        for (id, part) in [(1, "W1"), (2, "W2")] {
            board.push(Edit::Bench(Bench::DefineJumper {
                id,
                jumper: JumperDoc {
                    part: part.to_owned(),
                    bends: Vec::new(),
                    rgb: [200, 60, 60],
                },
            }));
        }
        apply(&mut session, Edit::Batch(board));

        // Accept the proposed sheet.
        let mut ids = Identities::seeded("after-acceptance");
        let accepted = super::super::sheet::accept(&session, &mut ids).unwrap();
        assert_eq!((accepted.wires, accepted.open.len()), (4, 0));
        apply(&mut session, accepted.edit);
        let circuit = bind(&session).unwrap();
        assert!(circuit.divergences.is_empty(), "the accepted sheet joins what the bench joins");
        let agreed = inputs(&session, &circuit).unwrap();
        assert!(differing(&agreed.drawn.groups, &agreed.wired.groups).is_empty());
        let drawn_bytes = session.bytes_of(&path).unwrap().to_vec();

        // Move W1 from C6 to E3, on the bench alone.
        apply(
            &mut session,
            Edit::Batch(vec![
                Edit::Bench(Bench::Vacate {
                    part: "W1".to_owned(),
                    pin: "2".to_owned(),
                }),
                Edit::Bench(Bench::Occupy {
                    part: "W1".to_owned(),
                    pin: "2".to_owned(),
                    socket: "E3".to_owned(),
                }),
            ]),
        );
        assert_eq!(
            session.bytes_of(&path).unwrap(),
            drawn_bytes.as_slice(),
            "the sheet is not edited by the bench"
        );

        // The two simulation inputs.
        let circuit = bind(&session).unwrap();
        let moved = inputs(&session, &circuit).unwrap();
        let five = ["J1.2", "J1.3", "R1.2", "R2.1", "R2.2"].map(str::to_owned).to_vec();
        assert_eq!(differing(&moved.drawn.groups, &moved.wired.groups), five);
        assert_eq!(moved.drawn.elements.len(), 2, "R1 and R2 As drawn");
        assert_eq!(moved.wired.elements.len(), 2, "R1 and R2 As wired");
        let text = moved.text();
        assert!(
            text.contains(&format!("As wired against As drawn: differ at {}", five.join(", "))),
            "{text}"
        );

        // J1.2's short, traced to both sockets and the jumpers that make it.
        let terminal = |label: &str| circuit.sheet.terminal(label).unwrap().clone();
        let traced = trace(&session, &circuit, &terminal("J1.2")).unwrap();
        assert!(traced.starts_with("J1.2 at A2 · "), "{traced}");
        assert!(
            traced.contains("joined on the bench to J1.3 at A3, R2.2 at D7"),
            "{traced}"
        );
        assert!(traced.contains("apart on the bench from R1.2 at B6"), "{traced}");
        assert!(traced.contains("W1 C2–E3"), "{traced}");
        assert!(traced.contains("W2 C3–C7"), "{traced}");
        let vin = trace(&session, &circuit, &terminal("J1.1")).unwrap();
        assert_eq!(vin, "J1.1 at A1 · no discrepancy: the bench joins it as the sheet does");

        // The third graph, from copper alone: it keeps the sheet's three groups, so it differs
        // from the moved bench exactly where the sheet does.
        let routed = moved.routed.as_ref().expect("the archive carries a board");
        assert!(differing(&moved.drawn.groups, &routed.groups).is_empty());
        assert_eq!(differing(&moved.wired.groups, &routed.groups), five);
        let copper = copper_text(&session, &circuit);
        assert!(copper.starts_with("3 copper island(s) reach a terminal"), "{copper}");
        assert!(copper.contains("against the sheet: agrees"), "{copper}");
        assert!(
            copper.contains(&format!("against the bench: differs at {}", five.join(", "))),
            "{copper}"
        );
    }
}
