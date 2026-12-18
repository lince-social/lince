//! **Add board from sheet**: a KiCad board authored from the accepted sheet, as one proposal.
//!
//! The board is written through the ECAD edit codec, never assembled as text here: a blank board
//! with the chosen copper stack and outline, then one placement per symbol with the pads of the
//! footprint the symbol names, then the net of every pad taken from the sheet's connectivity.
//! Each step is reopened and compared by the codec before the next one reads it, so a footprint
//! or a net the codec cannot write refuses the proposal instead of being left out.
//!
//! Tracks and vias are not invented. Routing is the builder's next edit ([`Edit::Sheet`] with
//! `AddSegment` and `AddVia`), and the islands the routed copper actually forms are what the
//! board review compares against the sheet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lince_ecad::Point;
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::footprint::{FootprintFile, Pad, PadShape};
use lince_ecad::kicad::library_table::LibraryTable;
use lince_ecad::kicad::sexpr::{Atom, Node, Source};
use lince_ecad::kicad::sheet::{PinId, SheetFile};
use lince_ecad::kicad::{BOARD_VERSION, Identities, Side};

use super::edit::{PendingEdit, Preview};
use super::{Session, Staged};
use crate::Error;
use crate::check::{Finding, Severity};
use crate::dependencies;
use crate::objects::{Discipline, ObjectKey, ObjectRef, directory};
use crate::session::{Change as FieldChange, Edit};

/// The most placements one proposal authors.
pub const MAX_PLACEMENTS: usize = 512;

/// Where one symbol's footprint goes on the new board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedPlacement {
    /// The footprint anchor in board nanometres: x right, y down, as KiCad stores it.
    pub at: Point,
    /// The placement angle KiCad writes, in thousandths of a degree.
    pub rotation_mdeg: i32,
    /// The face it is mounted on. A back placement is mirrored onto the back as KiCad stores it.
    pub side: Side,
}

/// What a builder chooses when adding the board: the copper stack, the outline and where each
/// footprint goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    /// Copper layers from the front face down: `F.Cu`, any `In<n>.Cu`, then `B.Cu`.
    pub copper: Vec<String>,
    /// The rectangular outline's far corner in nanometres; the near corner is the origin.
    pub outline: Point,
    /// Each symbol's placement, by reference designator. A symbol with none is refused by name.
    pub placements: BTreeMap<String, PlannedPlacement>,
}

impl BoardPlan {
    /// A two-layer board.
    pub fn two_sided(outline: Point) -> BoardPlan {
        BoardPlan {
            copper: vec!["F.Cu".to_owned(), "B.Cu".to_owned()],
            outline,
            placements: BTreeMap::new(),
        }
    }
}

/// One symbol the board must carry: its identity, the footprint it names and its pad nets.
struct Wanted {
    reference: String,
    value: String,
    path: String,
    lib_id: String,
    pads: Vec<Pad>,
    nets: BTreeMap<String, String>,
}

impl Session {
    /// Add the board to the existing project from the accepted sheet, with a starting layout: a
    /// two-layer board with every footprint on the front in one row, left to right by reference.
    ///
    /// The layout is a proposal to edit, not a placement decision; [`Session::add_board_from_sheet_with`]
    /// takes the builder's own stack, outline and placements.
    pub fn add_board_from_sheet(&self) -> Result<Preview, Error> {
        let (_, sheet) = self.accepted_sheet()?;
        let references: BTreeSet<String> = sheet
            .symbols()
            .iter()
            .filter(|symbol| !symbol.reference.starts_with('#'))
            .map(|symbol| symbol.reference.clone())
            .collect();
        const PITCH: i64 = 10_000_000;
        const MARGIN: i64 = 5_000_000;
        let mut plan = BoardPlan::two_sided([
            2 * MARGIN + PITCH * (references.len().max(1) as i64),
            20_000_000,
        ]);
        for (index, reference) in references.into_iter().enumerate() {
            plan.placements.insert(
                reference,
                PlannedPlacement {
                    at: [MARGIN + PITCH * index as i64, MARGIN],
                    rotation_mdeg: 0,
                    side: Side::Front,
                },
            );
        }
        self.add_board_from_sheet_with(&plan)
    }

    /// Add the board to the existing project from the accepted sheet, as the builder planned it.
    ///
    /// The proposal stays editable until it is applied, and applying it is one guarded edit that
    /// adds `electronics/<sheet>.kicad_pcb` and nothing else: the bench contact map is retained as
    /// the earlier physical implementation, and a displaced lead stays visible after the board
    /// exists.
    pub fn add_board_from_sheet_with(&self, plan: &BoardPlan) -> Result<Preview, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: "add board from sheet".to_owned(),
            reason,
        };
        let (sheet_path, sheet) = self.accepted_sheet()?;
        if self.first_under("electronics/", ".kicad_pcb").is_some() {
            return Err(refuse("this revision already carries a board".to_owned()));
        }
        if !sheet.sheets().is_empty() {
            return Err(refuse(format!(
                "{sheet_path} has child sheets; placing a hierarchical design is not supported yet, \
                 so no board is proposed"
            )));
        }
        let prefix = directory(Discipline::Electronics);
        let board_path = sheet_path.replace(".kicad_sch", ".kicad_pcb");
        let board_name = board_path
            .strip_prefix(prefix)
            .unwrap_or(&board_path)
            .to_owned();
        let wanted = self.wanted_placements(&sheet, plan)?;
        let mut ids = Identities::fresh();

        // 1. The blank board: the stack and the outline.
        let blank = blank_board(plan, &mut ids)?;
        let mut files = BTreeMap::from([(
            board_name.clone(),
            Source::parse(&board_name, blank.as_bytes()).map_err(refuse)?,
        )]);

        // 2. One placement per symbol, with its footprint's pads on the planned face.
        let mut placed: Vec<(String, Vec<String>)> = Vec::new();
        let mut adds = Vec::new();
        for one in &wanted {
            let at = plan.placements[&one.reference];
            let uuid = ids.next();
            let pads = one
                .pads
                .iter()
                .map(|pad| on_face(pad, at, &mut ids))
                .collect::<Result<Vec<_>, _>>()
                .map_err(refuse)?;
            placed.push((
                uuid.clone(),
                pads.iter().map(|pad| pad.number.clone()).collect(),
            ));
            adds.push(KicadEdit {
                file: board_name.clone(),
                target: Target::Root,
                change: Change::AddFootprint {
                    lib_id: one.lib_id.clone(),
                    uuid,
                    at: at.at,
                    rotation_mdeg: at.rotation_mdeg,
                    side: at.side,
                    path: Some(one.path.clone()),
                    reference: one.reference.clone(),
                    value: one.value.clone(),
                    pads,
                },
            });
        }
        // A sheet with nothing to place yet still gets its board: the stack and the outline.
        let with_parts = if adds.is_empty() {
            blank.into_bytes()
        } else {
            let staged = lince_ecad::kicad::edit::apply(&mut files, &adds).map_err(refuse)?;
            staged
                .bytes
                .get(&board_name)
                .cloned()
                .ok_or_else(|| refuse("the codec staged no board".to_owned()))?
        };
        files.insert(
            board_name.clone(),
            Source::parse(&board_name, &with_parts).map_err(refuse)?,
        );

        // 3. The net of every pad, from the sheet's connectivity.
        let mut nets = Vec::new();
        for (one, (uuid, numbers)) in wanted.iter().zip(&placed) {
            for number in numbers {
                let Some(net) = one.nets.get(number) else {
                    continue;
                };
                nets.push(KicadEdit {
                    file: board_name.clone(),
                    target: Target::Pad {
                        footprint: uuid.clone(),
                        pad: number.clone(),
                    },
                    change: Change::SetPadNet { net: net.clone() },
                });
            }
        }
        let bytes = if nets.is_empty() {
            with_parts
        } else {
            let staged = lince_ecad::kicad::edit::apply(&mut files, &nets).map_err(refuse)?;
            staged
                .bytes
                .get(&board_name)
                .cloned()
                .ok_or_else(|| refuse("the codec staged no board".to_owned()))?
        };

        let mut findings = self.check(None)?.findings;
        if let Err(blocked) = self.review.adoptable(dependencies::Phase::Custom) {
            for one in blocked {
                findings.push(Finding::plain(
                    "board.custom-review.blocked",
                    Severity::Error,
                    Vec::new(),
                    &one.to_string(),
                ));
            }
        }
        if let Some(contacts) = self.first_under("bench/", "contacts.csv") {
            findings.push(Finding::plain(
                "board.bench-map.passed",
                Severity::Note,
                Vec::new(),
                &format!("{contacts} is retained as the earlier physical implementation"),
            ));
        }
        let targets = vec![
            ObjectRef::source(&self.project, &sheet_path)?,
            ObjectRef::new(
                self.project.clone(),
                Vec::new(),
                Discipline::Electronics,
                ObjectKey::Source {
                    path: board_path.clone(),
                },
            )?,
        ];
        let sources = vec![board_path.clone()];
        let stale = self.stale_for(&sources.iter().cloned().collect());
        let role = self.registry.role_of(&board_path);
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        self.pending.borrow_mut().insert(
            token,
            PendingEdit {
                edit: Edit::Batch(adds.into_iter().chain(nets).map(Edit::Sheet).collect()),
                generation: self.generation,
                bytes: BTreeMap::from([(board_path.clone(), Staged::new(bytes, role))]),
                // The sheet the board was derived from must still be the one the preview read.
                base: self
                    .staged
                    .get(&sheet_path)
                    .map(|staged| BTreeMap::from([(sheet_path.clone(), staged.digest.clone())]))
                    .unwrap_or_default(),
                targets: targets.clone(),
                stale: stale.clone(),
            },
        );
        Ok(Preview {
            base: self.base.clone(),
            generation: self.generation,
            token,
            changes: targets
                .iter()
                .map(|object| FieldChange {
                    object: object.clone(),
                    field: "board",
                    from: None,
                    to: None,
                })
                .collect(),
            targets,
            sources,
            stale,
            findings,
            conflicts: Vec::new(),
        })
    }

    /// The accepted root sheet, parsed.
    fn accepted_sheet(&self) -> Result<(String, SheetFile), Error> {
        let path = self
            .first_under("electronics/", ".kicad_sch")
            .ok_or_else(|| Error::Unsupported {
                what: "add board from sheet".to_owned(),
                reason: "this revision has no accepted sheet to start from".to_owned(),
            })?;
        let bytes = &self.staged[&path].bytes;
        let name = path.rsplit('/').next().unwrap_or(&path);
        let sheet = SheetFile::parse(name, bytes).map_err(|reason| Error::Unsupported {
            what: path.clone(),
            reason,
        })?;
        Ok((path, sheet))
    }

    /// Every symbol the board must carry, with the footprint pads it names and the net of each
    /// pin, refusing by name a symbol with no placement, no footprint or a footprint this
    /// snapshot does not hold.
    fn wanted_placements(&self, sheet: &SheetFile, plan: &BoardPlan) -> Result<Vec<Wanted>, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: "add board from sheet".to_owned(),
            reason,
        };
        let graph = sheet.graph().map_err(refuse)?;
        let prefix = directory(Discipline::Electronics);
        let table = match self.staged.get(&format!("{prefix}fp-lib-table")) {
            Some(staged) => {
                Some(LibraryTable::parse("fp-lib-table", &staged.bytes).map_err(refuse)?)
            }
            None => None,
        };
        let mut seen = BTreeSet::new();
        let mut wanted = Vec::new();
        for symbol in sheet.symbols() {
            if symbol.reference.starts_with('#') || !seen.insert(symbol.reference.clone()) {
                continue;
            }
            if wanted.len() == MAX_PLACEMENTS {
                return Err(refuse(format!(
                    "the sheet holds more than {MAX_PLACEMENTS} symbols to place"
                )));
            }
            let reference = &symbol.reference;
            if !plan.placements.contains_key(reference) {
                return Err(refuse(format!(
                    "the plan places no footprint for {reference}"
                )));
            }
            let lib_id = symbol
                .footprint
                .clone()
                .filter(|f| !f.is_empty())
                .ok_or_else(|| refuse(format!("{reference} names no footprint on the sheet")))?;
            let (nickname, name) = lib_id.split_once(':').ok_or_else(|| {
                refuse(format!(
                    "{reference} names footprint {lib_id:?} without a library"
                ))
            })?;
            let table = table.as_ref().ok_or_else(|| {
                refuse(format!(
                    "{reference} needs {lib_id}, and this revision has no fp-lib-table"
                ))
            })?;
            let entry = table.entry(nickname).ok_or_else(|| {
                refuse(format!(
                    "{reference} needs library {nickname}, which the fp-lib-table does not list"
                ))
            })?;
            let folder = table
                .resolve(entry, Path::new(prefix.trim_end_matches('/')))
                .map_err(refuse)?;
            let file = format!("{}/{name}.kicad_mod", folder.to_string_lossy());
            let bytes = &self
                .staged
                .get(&file)
                .ok_or_else(|| {
                    refuse(format!(
                        "{reference} needs {file}, which this revision does not carry"
                    ))
                })?
                .bytes;
            let footprint = FootprintFile::parse(&file, bytes).map_err(refuse)?;
            let pads: Vec<Pad> = footprint.footprint().pads.clone();
            let mut nets = BTreeMap::new();
            for pad in &pads {
                if pad.number.is_empty() {
                    continue;
                }
                // The pin with the pad's number: the footprint's pad numbers are the symbol's
                // pin numbers, which is the mapping KiCad itself uses.
                let pin = PinId::root(&symbol.uuid, &pad.number);
                let Some(group) = graph.group_of(&pin) else {
                    continue;
                };
                let net = match graph.names.get(&group) {
                    Some(name) => name.clone(),
                    None => {
                        let first = graph.groups[group].iter().next().cloned().unwrap_or(pin);
                        format!(
                            "Net-({}-Pad{})",
                            sheet.reference_of(&first.symbol).unwrap_or("?"),
                            first.number
                        )
                    }
                };
                nets.insert(pad.number.clone(), net);
            }
            wanted.push(Wanted {
                reference: reference.clone(),
                value: symbol.value.clone(),
                path: format!("/{}", symbol.uuid),
                lib_id,
                pads,
                nets,
            });
        }
        if let Some(extra) = plan
            .placements
            .keys()
            .find(|reference| !seen.contains(*reference))
        {
            return Err(refuse(format!(
                "the plan places {extra}, which the sheet does not carry"
            )));
        }
        Ok(wanted)
    }
}

/// A library pad as it stands on the board: on the back face its contents are mirrored about the
/// footprint's x axis as KiCad stores them (y and the pad's own angle negate, the layer set faces
/// the other way), and its angle on the board includes the placement's.
fn on_face(pad: &Pad, at: PlannedPlacement, ids: &mut Identities) -> Result<Pad, String> {
    let mut pad = pad.clone();
    if matches!(pad.shape, PadShape::Custom) {
        return Err(format!(
            "pad {:?} has a custom outline, which this proposal cannot place",
            pad.number
        ));
    }
    if at.side == Side::Back {
        pad.at[1] = -pad.at[1];
        pad.rotation_mdeg = -pad.rotation_mdeg;
        if let Some(drill) = pad.drill.as_mut() {
            drill.offset[1] = -drill.offset[1];
        }
        pad.layers = pad.layers.iter().map(|layer| facing(layer)).collect();
    }
    pad.rotation_mdeg = (pad.rotation_mdeg + at.rotation_mdeg).rem_euclid(360_000);
    pad.uuid = Some(ids.next());
    Ok(pad)
}

/// The layer on the other face: `F.Paste` ↔ `B.Paste`; a wildcard such as `*.Cu` spans both.
fn facing(layer: &str) -> String {
    match layer.split_once('.') {
        Some(("F", rest)) => format!("B.{rest}"),
        Some(("B", rest)) => format!("F.{rest}"),
        _ => layer.to_owned(),
    }
}

/// A board with the planned copper stack, the usual technical layers and a rectangular outline,
/// and nothing placed on it.
fn blank_board(plan: &BoardPlan, ids: &mut Identities) -> Result<String, Error> {
    let refuse = |reason: String| Error::Unsupported {
        what: "add board from sheet".to_owned(),
        reason,
    };
    let copper = &plan.copper;
    let inner = copper.len().saturating_sub(2);
    let well_formed = copper.len() >= 2
        && copper.first().is_some_and(|l| l == "F.Cu")
        && copper.last().is_some_and(|l| l == "B.Cu")
        && copper[1..copper.len() - 1]
            .iter()
            .enumerate()
            .all(|(k, l)| *l == format!("In{}.Cu", k + 1));
    if !well_formed || inner > 30 {
        return Err(refuse(format!(
            "the copper stack {copper:?} is not F.Cu, In1.Cu .. In30.Cu in order, then B.Cu"
        )));
    }
    if plan.outline[0] <= 0 || plan.outline[1] <= 0 {
        return Err(refuse(format!(
            "the outline {:?} has no area",
            plan.outline
        )));
    }
    let text = |s: &str| Node::Atom(Atom::string(s));
    let sym = |s: &str| Node::Atom(Atom::symbol(s));
    let num = |n: i64| Node::Atom(Atom::number(n.to_string()));
    let mm = |nm: i64| Node::Atom(Atom::number(lince_ecad::kicad::nm_to_mm(nm)));
    // KiCad numbers F.Cu 0, B.Cu 2 and In<n>.Cu 2 + 2n; the technical layers keep their numbers.
    let mut layers = vec![Node::List(vec![num(0), text("F.Cu"), sym("signal")])];
    for k in 1..=inner {
        layers.push(Node::List(vec![
            num(2 + 2 * k as i64),
            text(&format!("In{k}.Cu")),
            sym("signal"),
        ]));
    }
    layers.push(Node::List(vec![num(2), text("B.Cu"), sym("signal")]));
    for (number, name) in [
        (13, "F.Paste"),
        (15, "B.Paste"),
        (5, "F.SilkS"),
        (7, "B.SilkS"),
        (1, "F.Mask"),
        (3, "B.Mask"),
        (25, "Edge.Cuts"),
        (35, "F.Fab"),
        (33, "B.Fab"),
    ] {
        layers.push(Node::List(vec![num(number), text(name), sym("user")]));
    }
    let board = Node::list(
        "kicad_pcb",
        vec![
            Node::list("version", vec![num(i64::from(BOARD_VERSION))]),
            Node::list("generator", vec![text("lince")]),
            Node::list(
                "general",
                vec![Node::list(
                    "thickness",
                    vec![Node::Atom(Atom::number("1.6"))],
                )],
            ),
            Node::list("paper", vec![text("A4")]),
            Node::list("layers", layers),
            Node::list(
                "setup",
                vec![Node::list("pad_to_mask_clearance", vec![num(0)])],
            ),
            Node::list(
                "gr_rect",
                vec![
                    Node::list("start", vec![num(0), num(0)]),
                    Node::list("end", vec![mm(plan.outline[0]), mm(plan.outline[1])]),
                    Node::list(
                        "stroke",
                        vec![
                            Node::list("width", vec![Node::Atom(Atom::number("0.05"))]),
                            Node::list("type", vec![sym("default")]),
                        ],
                    ),
                    Node::list("fill", vec![sym("no")]),
                    Node::list("layer", vec![text("Edge.Cuts")]),
                    Node::list("uuid", vec![text(&ids.next())]),
                ],
            ),
        ],
    );
    let mut out = lince_ecad::kicad::sexpr::write(&board);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}
