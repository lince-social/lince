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
}
