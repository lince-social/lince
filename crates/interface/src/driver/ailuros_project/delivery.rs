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
//! - **Materials.** Read through [`assigned`], the one seam to 06's material assignment. Until 06
//!   assigns a revision to a region, every region shows "no material assigned" and blocks release.
//! - **Tolerances.** The housing opening's fit (05: the plug within the opening) and every mate's
//!   linear and angular play.
//! - **Inspection.** One step per check the recipient performs (continuity, faces, drills, fit,
//!   firmware). A step holds evidence only when `evidence/inspection/<id>.json` is staged; until
//!   then it blocks publication, and editing stays available.
//! - **Dependencies.** The verified review's release blocks for the revision.
//!
//! Nothing is written: the prepared delivery is kept in this process ([`keep`]) and its status
//! lines re-read the project each turn, so a source changed after preparation shows as changed.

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
use lince_content::world::World;
use lince_ecad::fabrication::export_ipc2581;
use lince_ecad::fabrication_review::ReadLimits;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::footprint::{DrillHole, PadKind};
use lince_ecad::kicad::layout;
use lince_scene::doc::Document;
use lince_scene::ids::SlotId;

use super::{Castle, group, value};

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
    pub(crate) references: BTreeMap<String, String>,
}

thread_local! {
    /// The last delivery prepared per project in this process. Nothing of it is written.
    static PREPARED: RefCell<BTreeMap<String, Prepared>> = const { RefCell::new(BTreeMap::new()) };
}

/// Keep `prepared` as the project's current delivery preview.
pub(crate) fn keep(project: &ProjectId, prepared: Prepared) {
    PREPARED.with(|held| held.borrow_mut().insert(project.0.clone(), prepared));
}

/// The project's last prepared delivery, if any.
pub(crate) fn last(project: &ProjectId) -> Option<Prepared> {
    PREPARED.with(|held| held.borrow().get(&project.0).cloned())
}

/// The revision the project's sources make now.
pub(crate) fn revision(session: &Session) -> RevisionId {
    revision_of(session.project(), session.entry(), session.sources())
}

/// The 06 material assignment of `region`, read through this one function.
///
/// 06 has no assignment of a material revision to a region yet (`06-materials.lingua`, "Assign a
/// revision to a region from 04"), so no region has one and each says so. When 06 lands, this
/// reads its assignment and nothing else here changes.
pub(crate) fn assigned(_session: &Session, _region: &str) -> Option<MaterialUse> {
    None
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
        placements += 1;
        let side = match placement.side {
            lince_ecad::Side::Bottom => Side::Bottom,
            _ => Side::Top,
        };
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
            let at = placement.pad_at(pad);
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
        drills.push(through(release::millimetres(via.drill), true));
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
    observed: ReadbackResult,
    findings: Vec<Finding>,
    placements: Vec<PlacementCheck>,
}

/// Export `board` and read it back, comparing in one frame.
fn read_board(name: &str, board: &BoardFile) -> Result<Board, String> {
    let expected = accepted(board)?;
    let layout = layout::design(board).map_err(|e| format!("{name} is not a design: {e}"))?;
    let doc = lince_ecad::Document::new(1, layout.design.clone())
        .map_err(|e| format!("{name} is not accepted as a design: {e}"))?;
    let xml = export_ipc2581(&doc, doc.revision(), &layout.layers)
        .map_err(|e| format!("{name} does not export as IPC-2581C: {e}"))?;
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
    for placement in board.placements() {
        let Some(reference) = placement.reference() else {
            continue;
        };
        let side = match placement.side {
            lince_ecad::Side::Bottom => Side::Bottom,
            _ => Side::Top,
        };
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
        observed,
        findings,
        placements,
    })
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

/// An observation recorded for inspection step `id`, when one is staged.
fn observation(session: &Session, id: &str) -> Option<ObjectRef> {
    let path = format!("{INSPECTION}{id}.json");
    session.bytes_of(&path)?;
    ObjectRef::source(session.project(), &path).ok()
}

/// One inspection step, holding its staged observation when there is one.
fn step(session: &Session, id: &str, what: &str, method: &str, acceptance: String) -> InspectionStep {
    InspectionStep {
        id: id.to_owned(),
        what: what.to_owned(),
        method: method.to_owned(),
        acceptance,
        evidence: observation(session, id),
    }
}

/// Build the delivery of `typed` (or of the selection) from the project as it stands. Nothing is
/// written.
pub(crate) fn prepare(
    session: &Session,
    typed: &str,
    selected: Option<&ObjectKey>,
) -> Result<Prepared, String> {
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
        _ => assembly(doc).map(|(_, m)| m).unwrap_or_default(),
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
    let mut parts_of: BTreeMap<ObjectKey, String> = BTreeMap::new();
    let mut regions: Vec<String> = Vec::new();
    let mut expected_groups = Vec::new();

    for path in &with_boards {
        let bytes = session
            .bytes_of(path)
            .ok_or_else(|| format!("the project does not hold {path}"))?;
        let name = &path[ELECTRONICS.len()..];
        let file = BoardFile::parse(name, bytes).map_err(|e| format!("{path} does not read: {e}"))?;
        inspected.insert(path.clone());
        inspected.extend(sheets.iter().cloned());
        regions.push(path.clone());
        for placement in file.placements() {
            let Some(reference) = placement.reference() else {
                continue;
            };
            references.insert(placement.uuid.clone(), reference.to_owned());
            let key = ObjectKey::BoardPad {
                board: path.clone(),
                footprint: placement.uuid.clone(),
                pad: placement
                    .footprint
                    .pads
                    .first()
                    .map(|pad| pad.number.clone())
                    .unwrap_or_default(),
            };
            let part = match placement.footprint.property("Value") {
                Some(value) => format!("{} {value}", placement.lib_id),
                None => placement.lib_id.clone(),
            };
            parts_of.insert(key.clone(), part);
            occurrences.push(
                ObjectRef::new(project.clone(), Vec::new(), Discipline::Electronics, key)
                    .map_err(|e| e.to_string())?,
            );
        }
        match read_board(path, &file) {
            Ok(read) => {
                let stem = name.trim_end_matches(".kicad_pcb");
                let out = lince_ailuros_package::path::PackagePath::new(&format!(
                    "{}{stem}.xml",
                    release::DIRECTORY
                ))
                .map_err(|e| e.to_string())?;
                let mut inputs = vec![source(path.as_str())?];
                for sheet in &sheets {
                    inputs.push(source(sheet.as_str())?);
                }
                delivery
                    .files
                    .insert(out, Produced::new(read.bytes, inputs, PRODUCER, &at));
                expected_groups.push(read.observed.groups);
                findings.extend(read.findings);
                delivery.placements.extend(read.placements);
                delivery.readback = Some(read.observed);
            }
            Err(why) => unread.push(why),
        }
    }
    for (slot, design) in &members {
        let key = ObjectKey::Placement(*slot);
        parts_of.insert(key.clone(), design.clone());
        occurrences.push(
            ObjectRef::new(project.clone(), Vec::new(), Discipline::Assembly, key)
                .map_err(|e| e.to_string())?,
        );
        if design.starts_with(MECHANICAL) {
            regions.push(design.clone());
        }
        if session.bytes_of(design).is_some() {
            inspected.insert(design.clone());
        }
    }
    let of = |object: &ObjectRef| parts_of.get(&object.key).cloned();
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
        let groups: usize = expected_groups.iter().sum();
        delivery.inspection.push(step(
            session,
            "continuity",
            "every connected group is continuous and no other pair is joined",
            "continuity test between every pair of terminals against the inspection plan",
            format!("{groups} group(s) continuous, zero unintended joins"),
        ));
        let faces: Vec<String> = delivery
            .placements
            .iter()
            .map(|p| format!("{} {}", p.reference, p.side))
            .collect();
        delivery.inspection.push(step(
            session,
            "faces",
            "each part sits on its accepted face, unreflected",
            "visual inspection against the assembly drawing",
            faces.join(", "),
        ));
        let drills = delivery
            .readback
            .as_ref()
            .map(|r| format!("{} plated component hole(s), {} via(s)", r.component_holes, r.vias))
            .unwrap_or_else(|| "every drill of the accepted layout".to_owned());
        delivery.inspection.push(step(
            session,
            "drills",
            "drill diameters and plating",
            "pin gauge and visual check of each barrel",
            drills,
        ));
    }
    if kind != DeliveryKind::Board && session.bytes_of(OPENING).is_some() {
        delivery.inspection.push(step(
            session,
            "fit",
            "the plug passes the housing opening",
            "feeler gauge on each side of the plug in the opening",
            "a positive gap on each side".to_owned(),
        ));
    }

    // A programmed unit carries its firmware and the record of its installation (14).
    if kind == DeliveryKind::ProgrammedUnit {
        delivery.firmware = firmware(session, &project)?;
        if delivery.firmware.is_some() {
            delivery.inspection.push(step(
                session,
                "firmware",
                "the unit starts the delivered image",
                "boot log read on the bench supply",
                "the application start line".to_owned(),
            ));
        }
    }

    // The dependency review's own release blocks.
    if let Err(blocked) = session.verified_review().releasable(&at) {
        delivery.unresolved = blocked;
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

/// The delivery with each inspected source's digest as the project holds it now.
pub(crate) fn current(session: &Session, prepared: &Prepared) -> Delivery {
    let mut delivery = prepared.delivery.clone();
    for check in &mut delivery.sources {
        check.found = session
            .bytes_of(check.path.as_str())
            .map_or_else(|| "absent".to_owned(), release::digest);
    }
    delivery
}

/// Every reason the delivery may not be published now: the delivery's own, each region with no
/// material, each readback finding and each board that could not be read back. Editing stays
/// available whatever is listed.
pub(crate) fn blocking(session: &Session, prepared: &Prepared) -> Vec<String> {
    let delivery = current(session, prepared);
    let mut reasons: Vec<String> = delivery
        .blocks(&delivery.revision, &session.verified_review())
        .iter()
        .map(Blocking::to_string)
        .collect();
    for (region, found) in &prepared.materials {
        if found.is_none() {
            reasons.push(format!("{region}: no material assigned"));
        }
    }
    reasons.extend(prepared.findings.iter().map(|f| format!("readback: {}", f.text)));
    reasons.extend(prepared.unread.iter().map(|why| format!("readback: {why}")));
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
    let parts = delivery
        .parts
        .iter()
        .map(|line| {
            let named: Vec<String> = line
                .from
                .iter()
                .map(|o| match &o.key {
                    ObjectKey::BoardPad { footprint, .. } => prepared
                        .references
                        .get(footprint)
                        .cloned()
                        .unwrap_or_else(|| footprint.clone()),
                    ObjectKey::Placement(slot) => format!("occurrence {slot}"),
                    other => format!("{other:?}"),
                })
                .collect();
            format!("{} ×{} ({})", line.reference, line.quantity, named.join(", "))
        })
        .collect();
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
                    None => "no recorded observation".to_owned(),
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
        ("Delivery materials", none(materials)),
        ("Delivery tolerances", none(tolerances)),
        ("Delivery inspection", none(inspection)),
        ("Delivery readback", readback),
        ("Delivery dependencies", none(unresolved)),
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

/// The `Delivery` group: one status line per section of the prepared delivery.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Delivery");
    for (at, name) in [
        "Delivery target",
        "Delivery parts",
        "Delivery materials",
        "Delivery tolerances",
        "Delivery inspection",
        "Delivery readback",
        "Delivery dependencies",
        "Delivery preview",
        "Delivery blocked",
    ]
    .into_iter()
    .enumerate()
    {
        let v = view.clone();
        value(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let Some(prepared) = last(&shared.project) else {
                return Arc::from(if at == 0 {
                    "No delivery prepared: press Prepare handoff."
                } else {
                    ""
                });
            };
            let session = shared.session.borrow();
            let text = lines(&session, &prepared)
                .into_iter()
                .nth(at)
                .map(|(_, text)| text)
                .unwrap_or_default();
            Arc::from(text)
        });
    }
}

#[cfg(test)]
mod tests;
