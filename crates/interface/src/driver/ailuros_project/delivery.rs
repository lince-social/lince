//! **The manufacturing delivery** (19, "Choose Prepare handoff on the selected board, assembly or
//! kit … Present the parts list, materials, tolerances, inspection steps, readback and unresolved
//! dependencies together. Offer a recipient preview before writing any delivery.").
//!
//! [`prepare`] builds one [`Delivery`] of the project as it stands, for one target:
//!
//! - **What.** `Deliver` names it (`board`, `mount`, `kit` or `programmed-unit`); left empty, the
//!   selection does: a board pad, copper item or board file is that board, a mechanical source is
//!   the mount, a firmware source a programmed unit, an assembly placement the kit, and with
//!   nothing selected the project's one board. A programmed unit is the kit with its firmware (14).
//! - **Readback.** Each board is exported as IPC-2581 revision C (`lince_ecad::fabrication`) and
//!   read back by the independent reader ([`release::Ipc2581`]) from those exact bytes. The verdict
//!   compares that reconstruction with the one this module makes from the accepted `.kicad_pcb`
//!   ([`accepted`]): copper islands, pad centres with their faces, and drill spans, in one frame.
//!   A footprint whose pads come back on the other face is a mirrored placement.
//! - **Parts.** Counted from occurrences ([`release::resolve_quantities`]): the board's
//!   placements by footprint and value, the assembly's occurrences by design.
//! - **Materials.** Each region from 04 the delivery carries, a part `mechanical/<part>.json`,
//!   with the revision 06 assigned it, read through [`assigned`]. A mount, kit or programmed unit
//!   carries the assembly's mechanical occurrences, or every part of the project when it has no
//!   assembly. A part with no material says so and blocks release. A bare board is no 04 region:
//!   its laminate and copper are its stack (11), so it lists no 06 material.
//! - **Tolerances.** The housing opening's fit (05: the plug within the opening) and every mate's
//!   linear and angular play.
//! - **Inspection.** One step per check the recipient performs (continuity, faces, drills, fit,
//!   firmware). `Record inspection` keeps what a step observed as evidence and the step holds only
//!   while that observation meets its acceptance on the reviewed sources ([`inspection`]); until
//!   then it blocks publication, and editing stays available.
//! - **Dependencies.** The verified review's release blocks for the revision.
//! - **Drawings.** Each part's dimensioned sheet from its accepted feature history, under the
//!   ISO 2768-1 class typed in `Tolerance class`, and the assembly's ([`drawing`]). A part that
//!   cannot be drawn, toleranced or measured for its stock blocks release by name. Each sheet
//!   travels as `release/<part>.svg`, and a mount, kit or unit's assembly as
//!   [`drawing::ASSEMBLY_SVG`] with the plug drawn within its opening: every length with endpoints
//!   in Manufacturing drawing's canonical dimensioned line, the rest as numbered notes. They are
//!   derived members of the one set accepting stages (`release-drawing`).
//!
//! Preparing writes nothing: the prepared delivery is kept in this process ([`keep`]) and its
//! status lines re-read the project each turn, so a source changed after preparation shows as
//! changed, and a part turned onto the other face since review shows as a reflected placement.
//! `Publish delivery` writes the reviewed delivery under `release/` only when nothing blocks it,
//! and `Restore delivery` brings the last accepted one back ([`accepted`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::check::Finding;
use lince_ailuros_project::firmware_records;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use lince_ailuros_project::release::{
    self, Blocking, Delivery, DeliveryKind, Drill, Firmware, Frame, Geometry, InspectionStep,
    Installation, Ipc2581, MaterialUse, PadCentre, PlacementCheck, Produced, ReadbackResult, Side,
    SourceCheck, ToleranceNote,
};
use lince_ailuros_project::session::{Session, revision_of};
use lince_ailuros_project::{ProjectId, RevisionId};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
pub(super) fn fitted(file: &BoardFile,p: &lince_ecad::kicad::board::Placement) -> bool {
    shop::fitted(file,p)
}
use lince_ecad::fabrication_review::ReadLimits;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::footprint::{DrillHole, PadKind};
use lince_ecad::kicad::finished::Finished;
use lince_scene::doc::Document;
use lince_scene::ids::SlotId;

use super::{Castle, caption, group, value};

pub(crate) mod accepted;
pub(crate) mod drawing;
pub(crate) mod inspection;
pub(super) mod review;
mod occurrences;
mod shop;
pub(super) use shop::check_cut;
mod production;

const ELECTRONICS: &str = "electronics/";
const MECHANICAL: &str = "mechanical/";
const FIRMWARE: &str = "firmware/";
/// Where a recorded inspection observation is staged, per step id.
pub(crate) const INSPECTION: &str = "evidence/inspection/";
/// The housing opening 05 keeps.
const OPENING: &str = "mechanical/opening.json";
/// The producer every generated board file records.
const PRODUCER: &str = "lince-ecad fabrication::export_ipc2581 revision C, mm";

/// One prepared delivery and what was read to make it.
#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    /// The delivery, its sources as inspected at preparation.
    pub(crate) delivery: Delivery,
    /// What was delivered, in a builder's words.
    pub(crate) target: String,
    /// The readback verdict: every difference between the accepted layout and the delivery.
    pub(crate) findings: Vec<Finding>,
    /// Why a board was not read back, per board, when it could not be.
    pub(crate) unread: Vec<String>,
    /// Each region with its 06 assignment, or none.
    pub(crate) materials: Vec<(String, Option<MaterialUse>)>,
    /// The reference designators of each footprint UUID, for the parts list.
    pub(crate) references: BTreeMap<(String, String), String>,
    population_notes: Vec<String>,
    layouts: Vec<String>,
    fabrication: Vec<String>,
    // Files which could change automatic selection by appearing after
    // preparation, such as a second layout, omitted profile or new kit.
    candidates: BTreeSet<String>,
    /// What each inspection step's observation is judged against, from the accepted layout.
    pub(crate) expected: inspection::Expected,
    /// The dimensioned drawings of the accepted parts and of the assembly ([`drawing`]).
    pub(crate) drawings: drawing::Drawings,
}

thread_local! {
    /// The last delivery prepared per project in this process. Nothing of it is written.
    static PREPARED: RefCell<BTreeMap<String, Prepared>> = const { RefCell::new(BTreeMap::new()) };
}

/// Keep `prepared` as the project's current delivery preview, in place of any accepted delivery
/// the panel was showing.
pub(crate) fn keep(project: &ProjectId, prepared: Prepared) {
    PREPARED.with(|held| held.borrow_mut().insert(project.0.clone(), prepared));
    accepted::show(project, false);
}

/// The project's last prepared delivery, if any.
pub(crate) fn last(project: &ProjectId) -> Option<Prepared> {
    PREPARED.with(|held| held.borrow().get(&project.0).cloned())
}

/// Records an approved exception on the project's prepared delivery ([`Delivery::approve`]).
/// Answers how many it carries.
pub(crate) fn approve(project: &ProjectId, exception: release::Exception) -> Result<usize, String> {
    PREPARED.with(|held| {
        let mut held = held.borrow_mut();
        let prepared = held
            .get_mut(&project.0)
            .ok_or("no delivery is prepared: press Prepare handoff first")?;
        prepared
            .delivery
            .approve(exception)
            .map_err(|e| e.to_string())?;
        Ok(prepared.delivery.exceptions.len())
    })
}

/// The revision the project's sources make now.
pub(crate) fn revision(session: &Session) -> RevisionId {
    revision_of(session.project(), session.entry(), session.sources())
}

/// The 06 material assignment of `region` (a part, `mechanical/<part>.json`), read through this
/// one function: the revision `materials/library.json` assigns it now (`06-materials.lingua`,
/// "Assign a revision to a region from 04"), or `None` when it has none.
pub(crate) fn assigned(session: &Session, region: &str) -> Option<MaterialUse> {
    super::part::materials::material_of(session, region)
}

/// Whether `path` is a part, a region from 04 (`mechanical/<part>.json`), and not the housing
/// opening 05 keeps beside the parts.
fn is_part(path: &str) -> bool {
    path != OPENING && lince_specimen::properties::library::valid_region(path)
}

/// The project's boards, by package path.
fn boards(session: &Session) -> Vec<String> {
    session
        .sources()
        .keys()
        .filter(|path| path.starts_with(ELECTRONICS) && path.ends_with(".kicad_pcb"))
        .cloned()
        .collect()
}

/// The firmware folders the project keeps, by folder name.
fn firmware_folders(session: &Session) -> BTreeSet<String> {
    session
        .sources()
        .keys()
        .filter_map(|path| path.strip_prefix(FIRMWARE))
        .filter_map(|rest| rest.split_once('/').map(|(folder, _)| folder.to_owned()))
        .collect()
}

/// What is delivered: its kind and, for one board, which.
pub(crate) fn target(
    session: &Session,
    typed: &str,
    selected: Option<&ObjectKey>,
) -> Result<(DeliveryKind, Option<String>), String> {
    let boards = boards(session);
    let selected_board = match selected {
        Some(ObjectKey::BoardPad { board, .. } | ObjectKey::Copper { board, .. }) => {
            Some(board.clone())
        }
        Some(ObjectKey::Source { path }) if path.ends_with(".kicad_pcb") => Some(path.clone()),
        _ => None,
    };
    let one_board = |why: &str| -> Result<String, String> {
        if let Some(board) = &selected_board {
            return Ok(board.clone());
        }
        match boards.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(format!(
                "{why}: this project has no board yet; press Add board from sheet first"
            )),
            _ => Err(format!(
                "{why}: the project has {} boards; select one of them",
                boards.len()
            )),
        }
    };
    match typed.trim() {
        "board" => Ok((DeliveryKind::Board, Some(one_board("a board delivery")?))),
        "mount" => Ok((DeliveryKind::Mount, None)),
        "kit" => Ok((DeliveryKind::Kit, None)),
        "programmed-unit" => Ok((DeliveryKind::ProgrammedUnit, None)),
        "" => match selected {
            _ if selected_board.is_some() => {
                Ok((DeliveryKind::Board, selected_board.clone()))
            }
            Some(ObjectKey::Source { path }) if path.starts_with(MECHANICAL) => {
                Ok((DeliveryKind::Mount, None))
            }
            Some(ObjectKey::Source { path }) if path.starts_with(FIRMWARE) => {
                Ok((DeliveryKind::ProgrammedUnit, None))
            }
            Some(ObjectKey::Placement(_)) => Ok((DeliveryKind::Kit, None)),
            _ => Ok((
                DeliveryKind::Board,
                Some(one_board(
                    "select the board, assembly or kit, or type board, mount, kit or \
                     programmed-unit in Deliver",
                )?),
            )),
        },
        other => Err(format!(
            "Deliver {other:?} is not a delivery: type board, mount, kit or programmed-unit, or \
             leave it empty to deliver the selection"
        )),
    }
}

/// The face a KiCad placement sits on, as the delivery names it.
fn face(side: lince_ecad::kicad::Side) -> Side {
    match side {
        lince_ecad::kicad::Side::Front => Side::Top,
        lince_ecad::kicad::Side::Back => Side::Bottom,
    }
}

/// A drill's finished diameter in millimetres; a slot by its narrower side.
fn drill_mm(hole: &DrillHole) -> f64 {
    let nm = match hole {
        DrillHole::Circle(d) => *d,
        DrillHole::Oval(size) => size[0].min(size[1]),
    };
    release::millimetres(nm)
}

/// A plated or unplated drill through the whole stack.
fn through(diameter_mm: f64, plated: bool) -> Drill {
    Drill {
        from_layer: Side::Top.layer().to_owned(),
        to_layer: Side::Bottom.layer().to_owned(),
        diameter_mm,
        plated,
    }
}

/// What the accepted layout must read back, reconstructed from the `.kicad_pcb` alone: one
/// placement per referenced footprint, each pad's centre on its placement's face in the board
/// frame, every drill, and the copper islands by `refDes.pin`.
pub(crate) fn accepted(board: &BoardFile) -> Result<ReadbackResult, String> {
    let mut references: BTreeMap<&str, &str> = BTreeMap::new();
    let mut pads = BTreeMap::new();
    let mut drills = Vec::new();
    let mut nets: BTreeSet<&str> = BTreeSet::new();
    let mut placements = 0;
    let mut component_holes = 0;
    for placement in board.placements() {
        let Some(reference) = placement.reference() else {
            continue;
        };
        references.insert(placement.uuid.as_str(), reference);
        if placement.footprint.pads.iter().any(|p|p.kind.conducts()) {
            placements += 1;
        }
        let side = face(placement.side);
        for pad in &placement.footprint.pads {
            let plated = pad.kind == PadKind::ThruHole;
            if let Some(drill) = &pad.drill {
                drills.push(through(drill_mm(&drill.hole), plated));
                if plated {
                    component_holes += 1;
                }
            }
            if pad.number.is_empty() || pad.kind == PadKind::NpThruHole {
                continue;
            }
            let at = lince_ecad::kicad::finished::land(placement, pad);
            pads.insert(
                format!("{reference}.{}", pad.number),
                PadCentre {
                    x_mm: release::millimetres(at[0]),
                    y_mm: release::millimetres(at[1]),
                    side,
                },
            );
            if let Some(net) = placement.nets.get(&pad.number)
                && !net.is_empty()
            {
                nets.insert(net.as_str());
            }
        }
    }
    for via in board.vias() {
        let layers=board.copper_layers();
        let span=board.via_span(via,&layers)?;
        let mut ends=layers.iter().filter(|name|span.contains(*name));
        let from=ends.next().ok_or_else(||format!("via {} has no starting layer",via.uuid))?;
        let to=ends.next_back().ok_or_else(||format!("via {} has no ending layer",via.uuid))?;
        drills.push(Drill { from_layer:from.clone(),to_layer:to.clone(),
            diameter_mm:release::millimetres(via.drill),plated:true });
    }
    let islands = board
        .islands()
        .map_err(|e| format!("the accepted copper does not read: {e}"))?
        .into_iter()
        .map(|island| {
            island
                .pads
                .iter()
                .filter_map(|pad| {
                    references
                        .get(pad.footprint.as_str())
                        .map(|reference| format!("{reference}.{}", pad.pad))
                })
                .collect::<BTreeSet<String>>()
        })
        .filter(|island| !island.is_empty())
        .collect();
    Ok(ReadbackResult {
        placements,
        component_holes,
        vias: board.vias().len(),
        groups: nets.len(),
        geometry: Geometry {
            frame: Frame::Board,
            islands,
            pads,
            drills,
        },
        mismatches: Vec::new(),
    })
}

/// One board's IPC-2581C bytes and their independent readback against the accepted layout.
struct Board {
    bytes: Vec<u8>,
    /// What the accepted `.kicad_pcb` reconstructs to on its own.
    expected: ReadbackResult,
    observed: ReadbackResult,
    findings: Vec<Finding>,
    fabrication: Vec<String>,
    placements: Vec<PlacementCheck>,
    unpopulated: BTreeSet<String>,
}

/// Export `board` and read it back, comparing in one frame.
fn read_board(session:&Session, name: &str, board: &BoardFile, omit:&BTreeSet<String>) -> Result<Board, String> {
    let physical = Finished::read(board, [0,0])?;
    let expected = accepted(board)?;
    let chosen=super::board::chosen(session)?;
    let job=lince_ecad::fabrication::shop::prepare(&physical,&chosen.process,
        &super::board::constraints(session,board),omit)
        .map_err(|e| format!("{name} does not export as IPC-2581C: {e}"))?;
    let xml=job.xml;
    let reader = Ipc2581 {
        limits: ReadLimits::default(),
        copper_layers: board.copper_layers().len(),
    };
    let bytes = xml.into_bytes();
    let observed = release::read_back(Some(&reader), &bytes)
        .map_err(|e| format!("{name} does not read back: {e}"))?;
    let findings = release::check_readback(&expected, &observed);
    let got = observed.geometry.in_board_frame();
    let mut placements = Vec::new();
    let mut unpopulated = BTreeSet::new();
    for placement in board.placements() {
        if !placement.footprint.pads.iter().any(|p|p.kind.conducts()){continue}
        let Some(reference) = placement.reference() else {
            continue;
        };
        if omit.contains(&placement.uuid) {
            unpopulated.insert(reference.to_owned());
        }
        let side = face(placement.side);
        let prefix = format!("{reference}.");
        let mirrored = expected
            .geometry
            .pads
            .iter()
            .filter(|(pin, _)| pin.starts_with(&prefix))
            .any(|(pin, want)| got.pads.get(pin).is_some_and(|found| found.side != want.side));
        placements.push(PlacementCheck {
            reference: reference.to_owned(),
            side,
            mirrored,
        });
    }
    Ok(Board {
        bytes,
        expected,
        observed,
        findings,
        fabrication: job.blocks.into_iter().map(|why| format!("fabrication: {name}: {why}")).collect(),
        placements,
        unpopulated,
    })
}

/// Compare in each board's own frame before combining counts. Names carry
/// the same board prefix in the copper, placements and inspection sheet.
fn include_board(
    delivery: &mut Delivery,
    expected: &mut inspection::Expected,
    prefix: &str,
    placements: Vec<PlacementCheck>,
    unpopulated: &BTreeSet<String>,
    observed: ReadbackResult,
) {
    for mut placement in placements {
        let empty = unpopulated.contains(&placement.reference);
        placement.reference.insert_str(0, prefix);
        if empty {
            expected.unpopulated.insert(placement.reference.clone());
        } else {
            expected.faces.insert((placement.reference.clone(), placement.side));
        }
        // The footprint still participates in copper and orientation checks.
        delivery.placements.push(placement);
    }
    if prefix.is_empty() {
        delivery.readback = Some(observed);
        return;
    }
    let all = delivery.readback.get_or_insert_with(|| ReadbackResult::counts(0, 0, 0, 0));
    all.placements += observed.placements;
    all.component_holes += observed.component_holes;
    all.vias += observed.vias;
    all.groups += observed.groups;
    all.mismatches.extend(observed.mismatches);
    let geometry = observed.geometry.in_board_frame();
    all.geometry.drills.extend(geometry.drills);
    all.geometry.pads.extend(geometry.pads.into_iter().map(|(pin, at)| (format!("{prefix}{pin}"), at)));
    for island in geometry.islands {
        all.geometry.islands.insert(island.into_iter().map(|pin| format!("{prefix}{pin}")).collect());
    }
}

/// The assembly's occurrences, each with the design it places.
type Members = Vec<(SlotId, String)>;

/// The assembly placement and its occurrences with their designs, when the project has one.
fn assembly(doc: &Document) -> Option<(SlotId, Members)> {
    let slot = super::assembly::model::assembly(doc).ok().flatten()?;
    let members = super::assembly::model::members(doc, slot)
        .into_iter()
        .map(|m| (m.slot, m.design))
        .collect();
    Some((slot, members))
}

/// One inspection step. Its evidence is judged once the whole delivery is known
/// ([`inspection::held`]).
fn step(id: &str, what: &str, method: &str, acceptance: String) -> InspectionStep {
    InspectionStep {
        id: id.to_owned(),
        what: what.to_owned(),
        method: method.to_owned(),
        acceptance,
        evidence: None,
    }
}

/// The installation record of the project's first firmware folder, when it saw the unit start the
/// image (14): the firmware step's evidence. A record with no boot line holds nothing.
pub(crate) fn started(session: &Session) -> Result<ObjectRef, String> {
    let Some(folder) = firmware_folders(session).into_iter().next() else {
        return Err("the project keeps no firmware".to_owned());
    };
    let record = format!("{FIRMWARE}{folder}/{}", firmware_records::INSTALLATION);
    let Some(bytes) = session.bytes_of(&record) else {
        return Err(format!(
            "no installation record ({record}): install the unit, and its boot line is the \
             observation"
        ));
    };
    let installed =
        firmware_records::read_installation(&record, bytes).map_err(|e| e.to_string())?;
    match installed.started {
        Some(line) if !line.trim().is_empty() => {
            ObjectRef::source(session.project(), &record).map_err(|e| e.to_string())
        }
        _ => Err(format!(
            "{record} shows no boot line: the unit was not seen starting the image"
        )),
    }
}

/// Where each referenced part sits now, read from the current bytes of every board the delivery
/// inspected.
fn faces_now(session: &Session, layouts: &[String]) -> BTreeMap<String, Side> {
    let mut faces = BTreeMap::new();
    for (index, path) in layouts.iter().enumerate() {
        let path = path.as_str();
        let Some(bytes) = session.bytes_of(path) else {
            continue;
        };
        let name = path.strip_prefix(ELECTRONICS).unwrap_or(path);
        let Ok(file) = BoardFile::parse(name, bytes) else {
            continue;
        };
        for placement in file.placements() {
            if let Some(reference) = placement.reference() {
                let key = if layouts.len() > 1 {
                    format!("B{}/{reference}", index + 1)
                } else {
                    reference.to_owned()
                };
                faces.insert(key, face(placement.side));
            }
        }
    }
    faces
}

fn candidates(session: &Session, kind: DeliveryKind) -> BTreeSet<String> {
    session.sources().keys().filter(|path| {
        let path = path.as_str();
        path.starts_with("experiments/handoff.")
            || path == OPENING
            || (kind != DeliveryKind::Board && ["mechanical/", "assembly/", "materials/", "bench/"]
                .iter().any(|prefix| path.starts_with(*prefix)))
            || (kind != DeliveryKind::Mount && kind != DeliveryKind::Drawing
                && path.starts_with(ELECTRONICS))
            || (kind == DeliveryKind::ProgrammedUnit && path.starts_with(FIRMWARE))
    }).cloned().collect()
}

/// Build the delivery of `typed` (or of the selection) from the project as it stands, its parts
/// drawn under the ISO 2768-1 general tolerance `class` (`f`, `m`, `c` or `v`). Nothing is
/// written.
pub(crate) fn prepare(
    session: &Session,
    typed: &str,
    selected: Option<&ObjectKey>,
    class: &str,
) -> Result<Prepared, String> {
    let class = drawing::Class::parse(class)?;
    let (kind, board) = target(session, typed, selected)?;
    let project = session.project().clone();
    let at = revision(session);
    let mut delivery = Delivery::new(&at, kind);
    let with_boards = match kind {
        DeliveryKind::Board => board.clone().into_iter().collect(),
        DeliveryKind::Kit | DeliveryKind::ProgrammedUnit => boards(session),
        DeliveryKind::Mount | DeliveryKind::Drawing => Vec::new(),
    };
    let doc = session.scene();
    let members = match kind {
        DeliveryKind::Board => Vec::new(),
        _ => occurrences::leaves(doc)?,
    };
    let source = |path: &str| ObjectRef::source(&project, path).map_err(|e| e.to_string());
    let sheets: Vec<String> = session
        .sources()
        .keys()
        .filter(|p| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_sch"))
        .cloned()
        .collect();
    let mut inspected: BTreeSet<String> = BTreeSet::new();
    let mut findings = Vec::new();
    let mut unread = Vec::new();
    let mut references = BTreeMap::new();
    let mut occurrences = Vec::new();
    let mut parts_of: BTreeMap<ObjectRef, String> = BTreeMap::new();
    let mut population_notes = Vec::new();
    let mut fabrication = Vec::new();
    let mut regions: Vec<String> = Vec::new();
    let mut expected = inspection::Expected::default();

    let mut omitted = BTreeSet::new();
    let mut quantities: BTreeMap<String, usize> = BTreeMap::new();
    for member in &members {
        *quantities.entry(member.design.clone()).or_default() += 1;
    }
    shop::process::include(session,&mut delivery,board.as_deref(),&mut inspected,&mut quantities,&mut omitted)
        .unwrap_or_else(|e|unread.push(format!("Workshop decisions · {e}")));
    let mut process_inputs = inspected.clone();
    process_inputs.extend(session.sources().keys().filter(|path|path.starts_with(ELECTRONICS)
        && (path.ends_with(".kicad_pro") || path.ends_with(".kicad_dru"))).cloned());

    let orders = if with_boards.is_empty() {
        super::library::Orders::default()
    } else {
        super::library::Orders::read(session)?
    };
    process_inputs.extend(orders.inputs.iter().cloned());
    process_inputs.retain(|p| !sheets.contains(p));

    for (index, path) in with_boards.iter().enumerate() {
        let bytes = session
            .bytes_of(path)
            .ok_or_else(|| format!("the project does not hold {path}"))?;
        let name = &path[ELECTRONICS.len()..];
        let file = BoardFile::parse(name, bytes).map_err(|e| format!("{path} does not read: {e}"))?;
        inspected.insert(path.clone());
        inspected.extend(sheets.iter().cloned());
        inspected.extend(process_inputs.iter().cloned());
        let mut skip=BTreeSet::new();
        let copies = occurrences::copies(&members, path);
        if file.placements().len().saturating_mul(copies.len()).saturating_add(occurrences.len()) > 100_000 {
            return Err("This assembly exceeds 100,000 board positions.".into());
        }
        for placement in file.placements() {
            let Some(reference) = placement.reference() else {
                continue;
            };
            references.insert((path.clone(), placement.uuid.clone()), reference.to_owned());
            if !shop::fitted(&file,placement) || omitted.contains(&format!("{path}/{}",placement.uuid)) {
                skip.insert(placement.uuid.clone());
                population_notes.push(format!("Unpopulated · {path} · {reference} ×{}",copies.len()));
                continue;
            }
            let part = orders.board(placement)?;
            let Some(pad) = placement.footprint.pads.iter().find(|p| !p.number.trim().is_empty()) else {
                // Mechanical footprints may have mounting holes but no
                // terminal identity. Their kit position is the footprint UUID.
                population_notes.push(format!("{part} ×{} · {reference} on {path} · no numbered pads",copies.len()));
                continue;
            };
            let key = ObjectKey::BoardPad {
                board: path.clone(),
                footprint: placement.uuid.clone(),
                pad: pad.number.clone(),
            };
            for location in &copies {
                let object = ObjectRef::new(project.clone(), location.clone(), Discipline::Electronics, key.clone())
                    .map_err(|e| e.to_string())?;
                parts_of.insert(object.clone(), part.clone());
                occurrences.push(object);
            }
        }
        match read_board(session,path, &file, &skip) {
            Ok(mut read) => {
                fabrication.append(&mut read.fabrication);
                let prefix = if with_boards.len() > 1 {
                    population_notes.push(format!("B{} · {path}", index + 1));
                    format!("B{}/", index + 1)
                } else {
                    String::new()
                };
                let stem = name.trim_end_matches(".kicad_pcb");
                let out = lince_ailuros_package::path::PackagePath::new(&format!(
                    "{}{stem}.xml",
                    release::DIRECTORY
                ))
                .map_err(|e| e.to_string())?;
                let mut inputs = vec![source(path.as_str())?];
                for sheet in sheets.iter().chain(&process_inputs).filter(|input| *input != path) {
                    inputs.push(source(sheet.as_str())?);
                }
                // What the export's numbers mean, as `lince_ecad::fabrication` writes them.
                let basis = release::Basis::new(
                    "mm (IPC-2581 CadHeader MILLIMETER)",
                    "board top view, y up (the board's y reversed), origin at the source origin",
                    &format!("Board, stencil, legend and exposed test points from {path}. {}. Via tenting defaults to both faces. Single-stroke markings.",super::board::chosen(session)?.text()),
                );
                delivery.files.insert(
                    out,
                    Produced::new(read.bytes, inputs, PRODUCER, &at).based_on(basis),
                );
                expected.groups += read.expected.geometry.islands.len();
                expected
                    .drills
                    .extend(read.expected.geometry.drills.iter().map(|d| d.diameter_mm));
                findings.extend(read.findings);
                include_board(&mut delivery, &mut expected, &prefix, read.placements, &read.unpopulated, read.observed);
            }
            Err(why) => unread.push(why),
        }
    }
    for member in &members {
        let object = member.object(&project)?;
        let design = &member.design;
        parts_of.insert(object.clone(), design.clone());
        occurrences.push(object);
        if is_part(design) {
            regions.push(design.clone());
        }
        if session.bytes_of(design).is_some() {
            inspected.insert(design.clone());
        }
    }
    // A mount with no assembly is the project's parts themselves.
    if kind != DeliveryKind::Board && members.is_empty() {
        for path in session.sources().keys().filter(|path| is_part(path)) {
            regions.push(path.clone());
            inspected.insert(path.clone());
        }
    }
    let of = |object: &ObjectRef| parts_of.get(object).cloned();
    delivery.parts = release::resolve_quantities(&occurrences, &of);

    // Materials, through the one seam to 06.
    regions.sort();
    regions.dedup();
    let materials: Vec<(String, Option<MaterialUse>)> = regions
        .into_iter()
        .map(|region| {
            let found = assigned(session, &region);
            (region, found)
        })
        .collect();
    delivery.materials = materials.iter().filter_map(|(_, m)| m.clone()).collect();

    // Tolerances: the housing opening's fit and every mate's play.
    if let Some(bytes) = session.bytes_of(OPENING)
        && let Ok(opening) = lince_ailuros_project::opening::read(bytes)
    {
        inspected.insert(OPENING.to_owned());
        let note = ToleranceNote::new(
            source(OPENING)?,
            Quantity::new(opening.plug_width_mm, "mm"),
            Quantity::new(0.0, "mm"),
            Quantity::new(opening.opening_width_mm, "mm"),
        );
        if let Ok(note) = note {
            delivery.tolerances.push(note);
        }
    }
    if kind != DeliveryKind::Board
        && let Some((slot, _)) = assembly(doc)
        && let Some(placement) = doc.placements.get(&slot)
    {
        let feature = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Placement(slot),
        )
        .map_err(|e| e.to_string())?;
        for mate in &placement.mates {
            let linear = mate.tolerance.linear.to_f64() * 1000.0;
            let angular = mate.tolerance.angular.to_f64();
            for (play, unit) in [(linear, "mm"), (angular, "°")] {
                if let Ok(note) = ToleranceNote::new(
                    feature.clone(),
                    Quantity::new(0.0, unit),
                    Quantity::new(-play, unit),
                    Quantity::new(play, unit),
                ) {
                    delivery.tolerances.push(note);
                }
            }
        }
    }

    // Inspection steps the recipient performs.
    if !with_boards.is_empty() {
        delivery.inspection.push(step(
            "continuity",
            "every connected group is continuous and no other pair is joined",
            "continuity test between every pair of terminals against the inspection plan",
            format!(
                "{} group(s) continuous, zero unintended joins",
                expected.groups
            ),
        ));
        let faces: Vec<String> = delivery
            .placements
            .iter()
            .map(|p| {
                if expected.unpopulated.contains(&p.reference) {
                    format!("{} DNP", p.reference)
                } else {
                    format!("{} {}", p.reference, p.side)
                }
            })
            .collect();
        if !faces.is_empty() {
            delivery.inspection.push(step(
                "faces",
                "each fitted part sits on its accepted face and DNP positions are empty",
                "visual inspection against the assembly drawing",
                faces.join(", "),
            ));
        }
    }
    if !expected.drills.is_empty() {
        let mut diameters = expected.drills.clone();
        diameters.sort_by(|a, b| b.total_cmp(a));
        let diameters: Vec<String> = diameters.iter().map(|d| d.to_string()).collect();
        let drills = delivery
            .readback
            .as_ref()
            .map(|r| format!("{} plated component hole(s), {} via(s)", r.component_holes, r.vias))
            .unwrap_or_else(|| "every drill of the accepted layout".to_owned());
        let drills = format!(
            "{drills} · finished diameters {} mm, each within ±{} mm",
            diameters.join(", "),
            inspection::DRILL_TOLERANCE_MM
        );
        delivery.inspection.push(step(
            "drills",
            "drill diameters and plating",
            "pin gauge and visual check of each barrel",
            drills,
        ));
    }
    if kind != DeliveryKind::Board && session.bytes_of(OPENING).is_some() {
        delivery.inspection.push(step(
            "fit",
            "the plug passes the housing opening",
            "feeler gauge on each side of the plug in the opening",
            "a positive gap on each side".to_owned(),
        ));
    }

    // The dimensioned drawings of every part, from the accepted histories, and of the assembly.
    let mut drawings = drawing::draw(session, &materials, &quantities, class);
    for sheet in &drawings.sheets {
        if let Some(record) = lince_world::cad::exchange::part_of(&sheet.part)
            .map(lince_world::cad::exchange::record_path)
            .filter(|path| session.bytes_of(path).is_some())
        {
            inspected.insert(record);
        }
    }
    if kind != DeliveryKind::Board
        && let Some((slot, _)) = assembly(doc)
    {
        if let Err(why) = super::assembly::handoff::instructions(session) {
            drawings.unresolved.push(format!("Review the installation sequence · {why}"));
        }
        drawings.assembly = Some(drawing::assembly(session, &delivery, slot));
        for path in [
            lince_ailuros_project::connectors::PATH,
            lince_ailuros_project::removals::PATH,
            super::assembly::handoff::PATH,
            lince_ailuros_project::stock::PATH,
        ] {
            if session.bytes_of(path).is_some() {
                inspected.insert(path.to_owned());
            }
        }
    }

    // Each drawing as the recipient opens it, under release/ beside the sources it was drawn
    // from: a part's sheet, and for a mount, kit or programmed unit the assembly's sheet with the
    // plug drawn within its opening (19, line 7).
    let library = lince_specimen::properties::library::PATH;
    let present = |path: &str| session.bytes_of(path).is_some();
    let mut drawn: Vec<(String, Vec<u8>, Vec<ObjectRef>)> = Vec::new();
    let mut undrawn: Vec<String> = Vec::new();
    for sheet in &drawings.sheets {
        let mut inputs = vec![source(sheet.part.as_str())?];
        if present(library) {
            inputs.push(source(library)?);
        }
        if let Some(record) = lince_world::cad::exchange::part_of(&sheet.part)
            .map(lince_world::cad::exchange::record_path)
            .filter(|path| present(path))
        {
            inputs.push(source(&record)?);
        }
        let svg = drawing::svg(&sheet.drawing.sheet, &sheet.lengths, &[], &sheet.drawing.notes,&sheet.views);
        match svg {
            Ok(bytes) => drawn.push((
                format!("{}{}.svg", release::DIRECTORY, sheet.drawing.sheet),
                bytes,
                inputs,
            )),
            Err(why) => undrawn.push(format!("{}: {why}", sheet.part)),
        }
    }
    drawings.unresolved.extend(undrawn);
    if kind != DeliveryKind::Board {
        let fit: Vec<drawing::Length> = drawing::opening(session, OPENING).into_iter().collect();
        let (listed, notes) = match &drawings.assembly {
            Some(sheet) => (
                sheet
                    .dimensions
                    .iter()
                    .filter(|t| fit.is_empty() || t.feature.path() != Some(OPENING))
                    .cloned()
                    .collect::<Vec<_>>(),
                sheet.notes.clone(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        if !fit.is_empty() || drawings.assembly.is_some() {
            let mut inputs = Vec::new();
            for path in [
                OPENING,
                lince_ailuros_project::scene::PATH,
                lince_ailuros_project::board_measurements::PATH,
                lince_ailuros_project::bench::LAYOUT_PATH,
                lince_ailuros_project::bench::CONTACTS_PATH,
                lince_ailuros_project::connectors::PATH,
                lince_ailuros_project::removals::PATH,
                super::assembly::handoff::PATH,
                lince_ailuros_project::stock::PATH,
            ] {
                if present(path) {
                    inputs.push(source(path)?);
                }
            }
            // Both the occurrence transforms and the shapes that they place are drawing inputs.
            let mut designs = BTreeSet::new();
            designs.extend(members.iter().map(|member| member.design.as_str()).filter(|path| present(path)));
            designs.extend(materials.iter().map(|(path, _)| path.as_str()));
            designs.extend(with_boards.iter().map(String::as_str));
            for path in designs {
                if !inputs.iter().any(|input| input.path() == Some(path)) {
                    inputs.push(source(path)?);
                }
            }
            let geometry = production::assembly(session).unwrap_or_else(|why| {
                drawings.unresolved.push(format!("Incomplete assembly view · {why}"));
                Vec::new()
            });
            match drawing::svg("assembly", &fit, &listed, &notes,&geometry) {
                Ok(bytes) if !inputs.is_empty() => {
                    drawn.push((drawing::ASSEMBLY_SVG.to_owned(), bytes, inputs));
                }
                Ok(_) => {}
                Err(why) => drawings.unresolved.push(format!("the assembly sheet: {why}")),
            }
        }
    }
    for (path, bytes, inputs) in drawn {
        let out = lince_ailuros_package::path::PackagePath::new(&path).map_err(|e| e.to_string())?;
        let basis = release::Basis::new(
            "mm",
            "each view's own axes on the part's base plane, as its 04 feature history places it",
            &format!("general tolerances {} unless a dimension states its own", class.name()),
        );
        delivery.files.insert(
            out,
            Produced::new(bytes, inputs, drawing::SVG_PRODUCER, &at).based_on(basis),
        );
    }

    // A programmed unit carries its firmware and the record of its installation (14).
    if kind == DeliveryKind::ProgrammedUnit {
        delivery.firmware = firmware(session, &project)?;
        if delivery.firmware.is_some() {
            delivery.inspection.push(step(
                inspection::FIRMWARE,
                "the unit starts the delivered image",
                "boot log read on the bench supply",
                "the application start line".to_owned(),
            ));
        }
    }

    for sheet in &drawings.sheets{
        if let Err(e)=production::exports(session,&mut delivery,sheet,&mut inspected){
            unread.push(format!("{} · {e}",sheet.part))
        }
    }
    // Trace the inputs of each output, including drawings derived from another
    // generated file. A permission to share a project does not cover this act.
    let review = session.verified_review();
    let mut bindings = review.bindings(session);
    for (path, file) in &delivery.files {
        bindings.output(path.as_str(), file.input_paths().into_iter().map(|p| p.to_string()), &file.depends);
    }
    for (path, file) in &mut delivery.files {
        file.depends = bindings.inputs_for(path.as_str()).into_iter().collect();
    }
    for path in ["requirements/dependencies.json", "requirements/decisions.json"] {
        if session.bytes_of(path).is_some() {
            inspected.insert(path.to_owned());
        }
    }
    if let Err(blocked) = review.releasable(&at) {
        delivery.unresolved = blocked;
    }
    for file in delivery.files.values() {
        inspected.extend(file.input_paths().into_iter().map(|p| p.to_string()));
    }
    delivery.sources = inspected
        .iter()
        .filter_map(|path| {
            let bytes = session.bytes_of(path)?;
            let digest = release::digest(bytes);
            Some(SourceCheck {
                path: lince_ailuros_package::path::PackagePath::new(path).ok()?,
                inspected: digest.clone(),
                found: digest,
            })
        })
        .collect();
    // Each step holds only on an observation recorded against these very sources.
    for step in &mut delivery.inspection {
        step.evidence = inspection::held(session, &step.id, &delivery.sources, &expected).ok();
    }
    let target = match (&kind, &board) {
        (DeliveryKind::Board, Some(board)) => format!("board {board}"),
        _ => format!("{kind} of project {}", project.0),
    };
    Ok(Prepared {
        delivery,
        target,
        findings,
        unread,
        materials,
        references,
        population_notes,
        layouts: with_boards,
        fabrication,
        candidates: candidates(session, kind),
        expected,
        drawings,
    })
}

/// The firmware the project's first firmware folder delivers, with its installation record when
/// one is kept.
fn firmware(session: &Session, project: &ProjectId) -> Result<Option<Firmware>, String> {
    let Some(folder) = firmware_folders(session).into_iter().next() else {
        return Ok(None);
    };
    let record = format!("{FIRMWARE}{folder}/{}", firmware_records::INSTALLATION);
    let installation = match session.bytes_of(&record) {
        Some(bytes) => {
            Some(firmware_records::read_installation(&record, bytes).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let artifact = session
        .sources()
        .keys()
        .find(|path| path.starts_with(&format!("{FIRMWARE}{folder}/")))
        .cloned()
        .unwrap_or_else(|| record.clone());
    let artifact = ObjectRef::source(project, &artifact).map_err(|e| e.to_string())?;
    let installed = match &installation {
        Some(record) => Some(Installation {
            unit: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Firmware,
                ObjectKey::Unit {
                    serial: record.device_mac.clone(),
                },
            )
            .map_err(|e| e.to_string())?,
            at: record.at.clone(),
            by: record.authorized.clone(),
        }),
        None => None,
    };
    Ok(Some(Firmware {
        artifact,
        target: installation
            .as_ref()
            .map_or_else(|| format!("{folder}, not installed"), |r| r.chip.clone()),
        sha256: installation
            .as_ref()
            .map_or_else(String::new, |r| r.artifact_fingerprint.clone()),
        installed,
    }))
}

/// The delivery as the project holds it now: each inspected source's digest, each part that has
/// been turned onto the other face since review marked as a reflected placement, and each
/// inspection step holding only on an observation that is current and meets its acceptance.
pub(crate) fn current(session: &Session, prepared: &Prepared) -> Delivery {
    let mut delivery = prepared.delivery.clone();
    for check in &mut delivery.sources {
        check.found = session
            .bytes_of(check.path.as_str())
            .map_or_else(|| "absent".to_owned(), release::digest);
    }
    let faces = faces_now(session, &prepared.layouts);
    for placement in &mut delivery.placements {
        if faces
            .get(&placement.reference)
            .is_some_and(|now| *now != placement.side)
        {
            placement.mirrored = true;
        }
    }
    for step in &mut delivery.inspection {
        step.evidence = inspection::held(
            session,
            &step.id,
            &prepared.delivery.sources,
            &prepared.expected,
        )
        .ok();
    }
    delivery
}

/// Every reason the delivery may not be published now: the delivery's own, each region with no
/// material, each readback finding and each board that could not be read back. Editing stays
/// available whatever is listed.
pub(crate) fn blocking(session: &Session, prepared: &Prepared) -> Vec<String> {
    let delivery = current(session, prepared);
    let review = session.verified_review();
    let mut reasons: Vec<String> = delivery
        .blocks(&delivery.revision, &review)
        .iter()
        .map(Blocking::to_string)
        .collect();
    for path in candidates(session, delivery.kind).difference(&prepared.candidates) {
        reasons.push(format!("{path} was added after preparation. Review the handoff again."));
    }
    let share = delivery.shareable(&review);
    reasons.extend(share.refused);
    reasons.extend(share.excluded.into_iter().map(|(path, why)|format!("{path} · {why}")));
    reasons.extend(share.needs_review.into_iter().map(|p|format!("Review the withheld inputs of {p}")));
    for path in ["requirements/dependencies.json", "requirements/decisions.json"] {
        if session.bytes_of(path).is_some() && !delivery.sources.iter().any(|c| c.path.as_str()==path) {
            reasons.push(format!("New {path} · prepare the delivery again."));
        }
    }
    for (region, found) in &prepared.materials {
        if found.is_none() {
            reasons.push(format!("{region}: no material assigned"));
        }
    }
    // Keep the findings of the exact exported population. A changed board
    // also gets a new explanation, without silently replacing that review.
    reasons.extend(prepared.fabrication.iter().cloned());
    for check in &delivery.sources {
        let path = check.path.as_str();
        if check.found == check.inspected || !prepared.layouts.iter().any(|p| p == path) {
            continue;
        }
        if let Some(bytes) = session
            .bytes_of(path)
            .filter(|_| path.ends_with(".kicad_pcb"))
            && let Ok(board) = BoardFile::parse(path.rsplit('/').next().unwrap_or(path), bytes)
        {
            reasons.extend(super::board::release_blocks(session, &board, path));
        }
    }
    reasons.extend(prepared.findings.iter().map(|f| format!("readback: {}", f.text)));
    reasons.extend(prepared.unread.iter().map(|why| format!("readback: {why}")));
    reasons.extend(
        prepared
            .drawings
            .unresolved
            .iter()
            .map(|why| format!("drawing: {why}")),
    );
    // An observation that is recorded and does not hold says why, beside its missing check.
    for step in delivery.inspection.iter().filter(|s| s.evidence.is_none()) {
        if let Err(why) = inspection::held(
            session,
            &step.id,
            &prepared.delivery.sources,
            &prepared.expected,
        ) && why != inspection::NOT_RECORDED
        {
            reasons.push(format!("{}: {why}", step.id));
        }
    }
    reasons
}

/// The status lines, each `(name, text)`, for the prepared delivery as the project holds it now.
pub(crate) fn lines(session: &Session, prepared: &Prepared) -> Vec<(&'static str, String)> {
    let delivery = current(session, prepared);
    let none = |list: Vec<String>| {
        if list.is_empty() {
            "none".to_owned()
        } else {
            list.join(" | ")
        }
    };
    let mut parts:Vec<String> = delivery
        .parts
        .iter()
        .map(|line| {
            let named: Vec<String> = line
                .from
                .iter()
                .map(|o| match &o.key {
                    ObjectKey::BoardPad { board, footprint, .. } => {
                        let name = prepared.references.get(&(board.clone(), footprint.clone()))
                            .cloned().unwrap_or_else(|| footprint.clone());
                        if o.occurrence.is_empty() { name } else {
                            format!("{name} at {}", o.occurrence_path())
                        }
                    }
                    ObjectKey::Placement(_) if !o.occurrence.is_empty() => format!("occurrence {}",o.occurrence_path()),
                    ObjectKey::Placement(slot) => format!("occurrence {slot}"),
                    other => format!("{other:?}"),
                })
                .collect();
            format!("{} ×{} ({})", line.reference, line.quantity, named.join(", "))
        })
        .collect();
    parts.extend(prepared.population_notes.iter().cloned());
    if let Some((_,file))=delivery.files.iter().find(|(p,_)|p.as_str()=="release/kit-list.json"){
        parts.push(String::from_utf8_lossy(&file.bytes).into_owned());
    }
    let materials = prepared
        .materials
        .iter()
        .map(|(region, found)| match found {
            Some(m) => format!("{region}: {} at revision {}", m.material, m.revision),
            None => format!("{region}: no material assigned"),
        })
        .collect();
    let tolerances = delivery
        .tolerances
        .iter()
        .map(|t| {
            format!(
                "{} nominal {} within {} to {}",
                t.feature, t.nominal.text, t.limits.0.text, t.limits.1.text
            )
        })
        .collect();
    let inspection = delivery
        .inspection
        .iter()
        .map(|s| {
            format!(
                "{}: {} · {} · accept {} · {}",
                s.id,
                s.what,
                s.method,
                s.acceptance,
                match &s.evidence {
                    Some(evidence) => format!("observed in {evidence}"),
                    None => inspection::held(
                        session,
                        &s.id,
                        &prepared.delivery.sources,
                        &prepared.expected,
                    )
                    .err()
                    .unwrap_or_else(|| inspection::NOT_RECORDED.to_owned()),
                }
            )
        })
        .collect();
    let readback = match &delivery.readback {
        Some(r) => format!(
            "{} placement(s) · {} plated component hole(s) · {} via(s) · {} connected group(s) · \
             {} island(s) · {} finding(s){}",
            r.placements,
            r.component_holes,
            r.vias,
            r.groups,
            r.geometry.islands.len(),
            prepared.findings.len(),
            if prepared.findings.is_empty() {
                " · agrees with the accepted layout in one frame".to_owned()
            } else {
                format!(
                    ": {}",
                    prepared
                        .findings
                        .iter()
                        .map(|f| f.text.clone())
                        .collect::<Vec<_>>()
                        .join("; ")
                )
            }
        ),
        None if prepared.unread.is_empty() => "no board in this delivery".to_owned(),
        None => format!("not read back: {}", prepared.unread.join("; ")),
    };
    let unresolved = delivery.unresolved.iter().map(|b| b.to_string()).collect();
    let preview = delivery.preview();
    let shared = delivery.shareable(&session.verified_review());
    let preview_text = format!(
        "{} file(s): {} · {} parts line(s) · {} unresolved · excluded: {} · a shared copy carries \
         {} file(s) and {} notice(s) · nothing is written until the delivery is generated",
        preview.files.len(),
        none(
            preview
                .files
                .iter()
                .map(|(path, role, producer)| format!("{path} ({}, {producer})", role.as_str()))
                .collect()
        ),
        preview.parts,
        preview.unresolved,
        none(preview.excluded.clone()),
        shared.included.len(),
        shared.notices.len()
    );
    let blocked = blocking(session, prepared);
    let blocked = if blocked.is_empty() {
        "publishable: nothing blocks this delivery".to_owned()
    } else {
        format!(
            "{} reason(s) block publication; editing stays available: {}",
            blocked.len(),
            blocked.join(" | ")
        )
    };
    vec![
        (
            "Delivery target",
            format!(
                "{} · revision {} · {} source(s) inspected",
                prepared.target,
                delivery.revision,
                delivery.sources.len()
            ),
        ),
        ("Delivery parts", none(parts)),
        (
            "Delivery materials",
            if prepared.materials.is_empty() && delivery.kind == DeliveryKind::Board {
                "no 04 region: a bare board's laminate and copper are its stack (11)".to_owned()
            } else {
                none(materials)
            },
        ),
        ("Delivery tolerances", none(tolerances)),
        ("Delivery inspection", none(inspection)),
        (
            "Delivery basis",
            none(
                delivery
                    .files
                    .iter()
                    .map(|(path, produced)| match &produced.basis {
                        Some(basis) => format!(
                            "{path}: {} · from revision {} · {}",
                            basis.text(),
                            produced.at,
                            produced.producer
                        ),
                        None => format!("{path}: no units, origin or process stated"),
                    })
                    .collect(),
            ),
        ),
        (
            "Delivery exceptions",
            none(delivery.exceptions.iter().map(|e| e.text()).collect()),
        ),
        ("Delivery readback", readback),
        ("Delivery dependencies", none(unresolved)),
        ("Delivery drawing", drawing::text(&prepared.drawings)),
        ("Delivery preview", preview_text),
        ("Delivery blocked", blocked),
    ]
}

/// What Prepare handoff says about the delivery it prepared.
pub(crate) fn summary(session: &Session, prepared: &Prepared) -> String {
    let reasons = blocking(session, prepared).len();
    format!(
        "Delivery prepared: {} · {} parts line(s) · {} inspection step(s) · {} reason(s) block \
         publication",
        prepared.target,
        prepared.delivery.parts.len(),
        prepared.delivery.inspection.len(),
        reasons
    )
}

/// The section names of the Delivery group, in the order [`lines`] states them.
pub(crate) const SECTIONS: [&str; 12] = [
    "Delivery target",
    "Delivery parts",
    "Delivery materials",
    "Delivery tolerances",
    "Delivery inspection",
    "Delivery basis",
    "Delivery exceptions",
    "Delivery readback",
    "Delivery dependencies",
    "Delivery drawing",
    "Delivery preview",
    "Delivery blocked",
];

/// A typed field with its caption above it.
fn field(w: &mut World, row: NodeIdx, name: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        200,
    )
}

/// The `Delivery` group: one status line per section of the prepared delivery, or of the accepted
/// delivery once it is published or restored; the accepted delivery's own line; `Record
/// inspection`, `Publish delivery` and `Restore delivery`.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Delivery");
    shop::controls(w,section,view);
    for (at, name) in SECTIONS.into_iter().enumerate() {
        let v = view.clone();
        value(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            if accepted::showing(&shared.project)
                && let Ok(Some(record)) = accepted::read(&session)
            {
                let text = accepted::lines(&session, &record)
                    .into_iter()
                    .nth(at)
                    .map(|(_, text)| text)
                    .unwrap_or_default();
                return Arc::from(text);
            }
            let Some(prepared) = last(&shared.project) else {
                return Arc::from(if at == 0 {
                    "No delivery prepared: press Prepare handoff."
                } else {
                    ""
                });
            };
            let text = lines(&session, &prepared)
                .into_iter()
                .nth(at)
                .map(|(_, text)| text)
                .unwrap_or_default();
            Arc::from(text)
        });
    }
    {
        let v = view.clone();
        value(w, section, "Delivery accepted", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            Arc::from(accepted::summary(&session))
        });
    }

    // What a step observed, kept as evidence and judged against its acceptance.
    let row = look::wrap_row(w, section);
    let step = field(w, row, "Inspection step", 90.);
    let observed = field(w, row, "Inspection observed", 220.);
    use super::studies::records;
    caption(w,section,"Record each inspection separately. Give the original capture time in Unix milliseconds or now. For gaps and holes, enter absolute uncertainty in mm. Use zero only for exact counts or face identifications.");
    let [device,settings,time,error]=records::fields(w,section,[
        ("Inspection instrument","",155.),("Inspection configuration","",180.),
        ("Inspection time","",130.),("Inspection uncertainty","",90.)
    ]);
    records::show(w,section,view,"Inspection observations",move|w,s|{
        inspection::describe(s,&records::string(w,step))
    });
    {
        let v = view.clone();
        look::button(w, row, "Record inspection", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before recording an inspection.");
            };
            let id = look::field_text(w, step);
            let text = look::field_text(w, observed);
            let said = match last(&shared.project) {
                _ if accepted::showing(&shared.project) => Err(
                    "the panel shows the accepted delivery: press Prepare handoff for the delivery \
                     to inspect"
                        .to_owned(),
                ),
                None => Err(
                    "no delivery is prepared: press Prepare handoff, then record what each step \
                     observed"
                        .to_owned(),
                ),
                Some(prepared) => {
                    let mut session = shared.session.borrow_mut();
                    let [device,config,time,error]=records::values(w,[device,settings,time,error]);
                    lince_ailuros_project::study::measurement::Setup::read(
                        &device,&config,&time,&error,inspection::unit(id.trim())
                    ).and_then(|setup|inspection::record(&mut session, &prepared, &id, &text,&setup))
                }
            };
            match said {
                Ok(said) => {
                    *shared.work.contents.borrow_mut() =
                        super::project::staged_contents(&shared.session.borrow());
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(why) => v.say(w, format!("Nothing recorded: {why}")),
            }
        });
    }

    // An approved exception, travelling with the delivery and its record (19).
    let row = look::wrap_row(w, section);
    let departs = field(w, row, "Exception", 200.);
    let approver = field(w, row, "Approved by", 110.);
    let because = field(w, row, "Exception reason", 200.);
    {
        let v = view.clone();
        look::button(w, row, "Approve exception", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before approving an exception.");
            };
            if accepted::showing(&shared.project) {
                return v.say(
                    w,
                    "Nothing approved: the panel shows the accepted delivery. Press Prepare \
                     handoff for the delivery the exception belongs to.",
                );
            }
            let exception = release::Exception {
                what: look::field_text(w, departs),
                approved_by: look::field_text(w, approver),
                reason: look::field_text(w, because),
            };
            let text = exception.text();
            match approve(&shared.project, exception) {
                Ok(count) => {
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Approved: {text}. The delivery carries {count} exception(s); they \
                             publish with it."
                        ),
                    );
                }
                Err(why) => v.say(w, format!("Nothing approved: {why}")),
            }
        });
    }

    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Publish delivery", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before publishing a delivery.");
            };
            let published = {
                let mut session = shared.session.borrow_mut();
                accepted::publish(&mut session, &shared.project)
            };
            if published.is_ok() {
                *shared.work.contents.borrow_mut() =
                    super::project::staged_contents(&shared.session.borrow());
            }
            shared.changed(w);
            match published {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Restore delivery", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before restoring a delivery.");
            };
            let restored = accepted::restore(&shared.session.borrow(), &shared.project);
            shared.changed(w);
            match restored {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
}

#[cfg(test)]
mod tests;
