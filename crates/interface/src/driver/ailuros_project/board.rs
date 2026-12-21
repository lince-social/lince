//! The **Board** editor (11): a board added from the project's sheet, seen on both faces, a net
//! routed across layers, the cross-section, a pad picked on either face and a jump to its sheet
//! pin.
//!
//! `Add board from sheet` takes the selected `Stack` (2 or 4 copper layers), the `Outline width`
//! and `Outline height` in millimetres and any `Footprints` other than the ones the symbols name
//! (`R1=Ailuros:R_Other`), and proposes `electronics/<project>.kicad_pcb` through the project's
//! own writer: every part of the sheet placed once with its library footprint copied whole, every
//! pad on the net of its sheet pin, read back by the board codec. The proposal is the project's
//! one Board proposal, written as one guarded edit by `Accept board proposal`; `Board footprints`
//! then lists each placement with its footprint, anchor and pad nets, read from the applied board.
//! It waits on the project's dependency review: while the review blocks the Custom phase, nothing
//! is proposed and each blocked item is named ([`add_board`]).
//!
//! `Route net` lays one net from pad to pad: a track on the `First layer`, a through via at `Via
//! X`, `Via Y` when the route changes layer, and a track on the `Last layer`. A pad that is not on
//! the net, or a track on a layer its pad does not reach, is refused by name. `Flip part` turns a
//! part over onto the other face through the KiCad writer's own flip. `Move part` moves the `Part`
//! to `Move X`, `Move Y` millimetres on its face, at the `Turn` in degrees when one is typed (any
//! angle, on either face) and at the turn it has otherwise, one guarded edit; an anchor off the
//! drawn outline or in a cutout is refused. Its pads and texts turn with it, and every track start
//! on one of its pads moves to where that pad lands, keeping its identity, so a net routed to the
//! part stays joined; the far end of each track stays, and `Board` says whether each net is still
//! joined ([`pose_part`]).
//!
//! `Draw outline` replaces the board's outline with the `Shape` (two `x, y` corners of a
//! rectangle, three or more points of a polygon, or `circle x, y, r`, in millimetres) and `Add
//! cutout` cuts the `Shape` out of the board; `Remove cutout` removes the cutout at `Hole X`, `Hole
//! Y`, and `Add mounting hole` places an unplated `Hole drill` hole there as KiCad's own
//! `MountingHole` footprints are. Each is one guarded edit on `Edge.Cuts` or the placements, and is
//! refused when it would leave a pad off the board or cut into copper ([`draw_outline`],
//! [`add_cutout`], [`add_mounting_hole`]). The drawing, routing and `Copper check` read the drawn
//! shape as it is.
//!
//! `Select process` writes the preset named in `Process` into the project's `.kicad_pro` as one
//! guarded edit, under the keys KiCad's own rule check reads ([`select_process`]);
//! `Fabrication process` states the selection, or the editor's default when there is none.
//! `Stack and planes` states the cross-section and every track's reference planes and impedance
//! ([`planes_text`]). `Board rules` checks the board on its own stack against the selected
//! process, with the length and differential pair constraints the project's `.kicad_dru` states,
//! and names what the process cannot make ([`rules_report`]); the delivery (19) will not release
//! a board while any such thing is left ([`release_blocks`]). `Board fabrication` writes and reads
//! back its delivery, both read exactly from the same staged board bytes the
//! routing edits and stamped with the one revision they were read from ([`revision_of`]): the
//! saved revision the draft is based on, the draft's generation and the board's digest. The shop
//! reads the exact profile and unplated drills alongside the copper model. A writer restricted to
//! a rectangular design cannot supply separate files for those shapes. The Laboratory's
//! `Board rules` and `Board fabrication` benches stay on their B43 fixture as its tests.
//!
//! `Remove via` removes the via whose land covers `Via X`, `Via Y`, and `Add track` lays one track
//! from `Track from X`, `Track from Y` to `Track to X`, `Track to Y` on the `First layer`, named
//! `Net`, `Track width` wide: the two edits a builder breaks and bridges copper with, each one
//! guarded edit the project's Undo reverts. `Copper check` compares the copper with the sheet by
//! terminal identity and copper contact alone ([`copper_text`]): a net name written on a track
//! decides nothing, so a missing via is an open that names the pieces each pad lands on
//! (`J1.2 | R1.2, R2.1`), and a track named SENSE touching RET is a short whatever it is called.
//! `Board bindings` follows each hardware binding to the pad its sheet pin answers to, and says
//! whether the layout fields it stored still name that pad ([`bindings_text`]).
//!
//! **Routing by selection** (11, "Route by selecting a net or pad"). `Route selection` routes
//! the picked pad to the nearest pad of its net its copper does not reach yet; with a track or
//! via picked instead, or else the `Net` typed, it lays every remaining connection of that net
//! ([`route_selection`], [`tracks`]): straight, then with one bend, then through a via, on the
//! first path that keeps [`ROUTER`]'s clearance from other nets, unplated holes and slots, the
//! edge and keepouts, pushing free tracks of other nets aside when that clears it. `Remaining
//! connections` names, after every edit, what each net still needs, read from copper contact
//! alone, and the drawing draws each as a straight green line. `Pick track` selects the track or
//! via under `Track X`, `Track Y` (on `Track layer` when typed); `Lock track`, `Unlock track`,
//! `Remove track`, `Bend track`, `Drag track` and `Push aside` act on it, or on its whole route
//! when `Scope` is `route` ([`track_op`]); a locked track is never moved, pushed or removed. A
//! typed end of `Add track`, a bend and a drag target is caught by a pad, a via or a track end,
//! else by the `Snap grid` ([`snapped`]). Each is one guarded edit the project's Undo takes back whole.
//!
//! **Pours and keepouts.** `Add pour` pours the `Pour net` over the `Pour shape` on the `Pour
//! layers`, filled clear of other nets and joined to its own pads by thermal spokes ([`pour`]);
//! `Add keepout` forbids what `Forbid` lists inside the shape; `Remove zone` removes the one
//! holding `Track X`, `Track Y`. Every edit that moves copper refills the pours it leaves out of
//! date, `Refill pours` refills them by hand, and `Pours` says whether each fill matches.
//!
//! `Preview sheet changes` reads what the sheet now asks of the board and holds the proposal that
//! brings the board to it ([`lince_ecad::kicad::update`]); `Sheet changes` names every addition,
//! removal, rename, changed value, footprint and pad net, every net renamed with its tracks, the
//! locked placements it keeps and what it leaves untouched. A placement is matched to its symbol
//! by instance path, so a renamed part keeps its pose and its tracks. `Accept sheet changes`
//! applies it as one guarded edit, unless the board or the sheet changed since it was read: then
//! it is refused and each conflicting change is named ([`outdated`]). Where the board exchanged
//! the nets of two equivalent pins, `Back-annotate swaps` carries the swap to the sheet instead.
//!
//! The `Board drawing` shows the board twice: on the left as seen from the front, on the right as
//! seen from the back, mirrored as a person turning the board over sees it. A pad drawn filled is on
//! that face; a through-hole land is ringed on both; a pad on the other face is not drawn; a track
//! is a line and a via a ring with a dot. The selected terminal is boxed on every face it is on:
//! every pad of the function the one selection names, whether that is a pad of the board or a
//! sheet pin of a part placed on it, so a repeated ground or an exposed thermal pad shows with its
//! pin, and a flipped part's pads show on the back. `Board terminal` names it. `Board` states
//! the placements, their faces and whether each net is joined in copper, and `Cross-section` the
//! stack from the front down with what lies on each copper layer. `Board frame` states the
//! accepted outline, every hole through it and every placement with its face and angle, the one
//! frame the assembly (05) and manufacturing (19) read ([`lince_ecad::kicad::frame`]), and names a
//! hole off the board.
//!
//! `Pick pad` picks the pad under `Pick X`, `Pick Y` on the `Face` (`front` or `back`), so a
//! surface pad of a flipped part is picked from the back alone; it becomes the one selection of
//! the project. `Jump to sheet pin` follows the selected pad's placement path to the sheet pin it
//! answers to and selects that.
//!
//! `Open 05 beside the board` places the project's board in the assembly (05) as one guarded edit,
//! when it is not there yet, and says which occurrence it is, so fit is checked against the
//! mechanical parts beside it ([`super::assembly::open_beside_board`]).

use std::collections::BTreeMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bindings::Bindings;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{BoardPlan, Edit, Preview, Session};
use lince_content::image::ImageFit;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::{BoardFile, DiscrepancyKind, Keepout, PadRef, PourSettings};
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::local_terminal;
use lince_ecad::kicad::edit::{self as kicad_edit, Change, EdgeShape, Target};
use lince_ecad::kicad::layout;
use lince_ecad::kicad::sheet::PinId;
use lince_ecad::kicad::new_board::{MAX_TRACK, MIN_TRACK, RouteRequest, route_net};
use lince_ecad::kicad::project::ProjectFile;
use lince_ecad::kicad::rules::RulesFile;
use lince_ecad::rules::pairs::Constraints;
use lince_ecad::rules::process::{self, Process};
use lince_ecad::rules::stack::Ply;
use lince_ecad::kicad::footprint::{Drill, DrillHole, Pad, PadKind, PadShape};
use lince_ecad::kicad::frame;
use lince_ecad::kicad::{pour, tracks};
use lince_ecad::kicad::update;
use lince_ecad::kicad::{Identities, Side as Placed, mm_to_nm, nm_to_mm, rotate};
use lince_ecad::routing::{self, View};
use lince_ecad::rules::{self, Object};
use lince_ecad::{Document, fabrication, fabrication_review};
use lince_ecad::{Point, Side};

use super::library::draw::{Canvas, Fit};
use super::{Castle, Shared, caption, group};

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";
/// The board drawing, pixels: the front on the left, the back on the right.
pub(super) const DRAWING: [u32; 2] = [480, 200];

const EDGE: [u8; 4] = [210, 210, 215, 255];
const FRONT: [u8; 4] = [196, 140, 72, 255];
const BACK: [u8; 4] = [90, 140, 200, 255];
const PICKED: [u8; 4] = [236, 120, 110, 255];
/// A remaining connection, drawn straight from pad to pad.
const RATS: [u8; 4] = [150, 220, 150, 255];

fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        64,
    )
}

/// A length typed in millimetres.
fn length(what: &str, text: &str) -> Result<i64, String> {
    mm_to_nm(text.trim().trim_end_matches("mm").trim(), what)
}

/// The project's board: its member path, its name in the KiCad project and its parsed file.
/// `None` while the project has none.
fn board_of(shared: &Shared) -> Option<Result<(String, String, Arc<BoardFile>), String>> {
    let session = shared.session.borrow();
    let selected = shared.selected().and_then(|object| match object.key {
        ObjectKey::BoardPad { board, .. } => Some(board),
        _ => None,
    });
    let (path, _) = session
        .sources()
        .iter()
        .find(|(p, _)| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb")
            && selected.as_ref().is_none_or(|s| s == *p))?;
    let name = path[ELECTRONICS.len()..].to_owned();
    Some(session.board_file(path).map(|b| (path.clone(), name, b)))
}

/// The board, or why there is none to act on.
fn the_board(shared: &Shared) -> Result<(String, String, Arc<BoardFile>), String> {
    board_of(shared).unwrap_or_else(|| {
        Err("this project has no board yet: press Add board from sheet first".to_owned())
    })
}

fn face(side: Side) -> &'static str {
    match side {
        Side::Top => "front",
        Side::Bottom => "back",
        Side::Both => "both faces",
    }
}

/// The face a placement sits on, as the board file states it.
fn placed(side: Placed) -> &'static str {
    match side {
        Placed::Front => "front",
        Placed::Back => "back",
    }
}

/// What the board holds, in one line: its file, its copper, each placement with its face and
/// anchor, and each net joined in copper or still open.
pub(super) fn board_text(name: &str, board: &BoardFile) -> String {
    let copper = board.copper_layers();
    let mut parts = vec![format!(
        "{name} · {} copper layers ({})",
        copper.len(),
        copper.join(", ")
    )];
    let mut placed: Vec<String> = board
        .placements()
        .iter()
        .map(|p| {
            format!(
                "{} {} at ({}, {}) mm",
                p.reference().unwrap_or("?"),
                placed(p.side),
                nm_to_mm(p.at[0]),
                nm_to_mm(p.at[1])
            )
        })
        .collect();
    placed.sort();
    parts.push(placed.join(", "));
    match layout::copper(board) {
        Err(why) => parts.push(format!("its copper cannot be read: {why}")),
        Ok(layout) => {
            let mut nets: Vec<String> = layout
                .design
                .nets
                .iter()
                .map(|(&id, net)| {
                    match routing::connectivity_on(&layout.design, id, &layout.layers) {
                        Ok(c) if c.connected() => format!("{} joined", net.name),
                        Ok(c) => format!("{} open in {} pieces", net.name, c.pins_by_island().len()),
                        Err(why) => format!("{} unreadable: {why}", net.name),
                    }
                })
                .collect();
            nets.sort();
            parts.push(format!("nets: {}", nets.join(", ")));
        }
    }
    parts.join(" · ")
}

/// The board's accepted frame, the outline, holes and placements the assembly (05) and
/// manufacturing (19) read ([`frame::frame`]), or why it cannot be accepted.
pub(super) fn frame_text(board: &BoardFile) -> String {
    match frame::frame(board) {
        Ok(frame) => frame.text(),
        Err(why) => format!("not accepted: {why}"),
    }
}

/// The stack from the front face down ([`layout::stack`]: the board's stated stackup, else the
/// standard one for its copper), each copper layer with the tracks and vias on it by net.
pub(super) fn section_text(board: &BoardFile) -> String {
    let copper = board.copper_layers();
    let stack = match layout::stack(board) {
        Ok(stack) => stack,
        Err(why) => return format!("the stack does not read: {why}"),
    };
    let mut out = Vec::new();
    for ply in stack.plies() {
        let (layer, thickness) = match ply {
            Ply::Copper { name, thickness } => (name.as_str(), *thickness),
            Ply::Dielectric { kind, thickness, .. } => (kind.as_str(), *thickness),
        };
        let mut line = format!("{layer} {} mm", nm_to_mm(thickness));
        if copper.iter().any(|c| c == layer) {
            let mut tracks: BTreeMap<&str, usize> = BTreeMap::new();
            for s in board.segments().iter().filter(|s| s.layer == layer) {
                *tracks.entry(s.net.as_deref().unwrap_or("no net")).or_default() += 1;
            }
            if tracks.is_empty() {
                line.push_str(": no tracks");
            } else {
                line.push_str(&format!(
                    ": {}",
                    tracks
                        .iter()
                        .map(|(net, n)| format!("{net} {n} track(s)"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        out.push(line);
    }
    let vias: Vec<String> = board
        .vias()
        .iter()
        .map(|v| {
            format!(
                "{} via at ({}, {}) mm through {}, {} mm drill",
                v.net.as_deref().unwrap_or("no net"),
                nm_to_mm(v.at[0]),
                nm_to_mm(v.at[1]),
                v.layers.join("–"),
                nm_to_mm(v.drill)
            )
        })
        .collect();
    if !vias.is_empty() {
        out.push(vias.join(", "));
    }
    out.join(" · ")
}

/// The pad picked at `at` on `side`: the placement's UUID, the pad and the part's reference.
pub(super) fn pick_pad(
    board: &BoardFile,
    at: Point,
    side: Side,
) -> Result<Option<(String, String, String)>, String> {
    let layout = layout::copper(board)?;
    let Some(pin) = routing::pick(&layout.design, &View::Board { at, side }, 0) else {
        return Ok(None);
    };
    let seen = routing::cross_select(&layout.design, pin)?;
    let uuid = layout
        .placements
        .iter()
        .find(|(_, id)| **id == pin.instance)
        .map(|(uuid, _)| uuid.clone())
        .ok_or("the picked part has no placement")?;
    Ok(Some((uuid, seen.footprint_pad, seen.package)))
}

/// The proposal `Add board from sheet` makes from the typed `Stack`, `Outline width`, `Outline
/// height` and `Footprints`: the project's own writer
/// ([`Session::add_board_from_sheet_with`]), which places every library footprint whole through
/// the codec, each pad on its sheet net, in a row across the outline. Nothing is written until the
/// proposal is accepted. Refused while the project's dependency review blocks the Custom phase
/// (11, "After 09–10 and the Custom dependency review"), naming each blocked item, and refused by
/// the writer when the revision already carries a board or a part has no footprint.
pub(super) fn add_board(session: &Session, typed: &[String; 4]) -> Result<Preview, String> {
    if let Err(blocked) = session
        .verified_review()
        .adoptable(lince_ailuros_project::dependencies::Phase::Custom)
    {
        let each: Vec<String> = blocked.iter().map(ToString::to_string).collect();
        return Err(format!(
            "the Custom dependency review blocks it: {}",
            each.join("; ")
        ));
    }
    let plan = BoardPlan::typed(&typed[0], &typed[1], &typed[2], &typed[3])
        .map_err(|e| super::refusal("Add board from sheet", &e))?;
    session
        .add_board_from_sheet_with(&plan)
        .map_err(|e| super::refusal("Add board from sheet", &e))
}

/// Each placement of the applied board on one line: its reference, the footprint it carries, its
/// anchor and every pad's net, read from the board file itself (`J1 Ailuros:J1_Test at (5.9,
/// 7.46) mm: 1 VIN, 2 SENSE, 3 RET`).
pub(super) fn placed_text(board: &BoardFile) -> String {
    let mut lines: Vec<String> = board
        .placements()
        .iter()
        .map(|p| {
            let nets: Vec<String> = p
                .nets
                .iter()
                .map(|(pad, net)| format!("{pad} {net}"))
                .collect();
            format!(
                "{} {} at ({}, {}) mm: {}",
                p.reference().unwrap_or("?"),
                p.lib_id,
                nm_to_mm(p.at[0]),
                nm_to_mm(p.at[1]),
                if nets.is_empty() {
                    "no net".to_owned()
                } else {
                    nets.join(", ")
                }
            )
        })
        .collect();
    lines.sort();
    lines.join("; ")
}

/// The sheet pin `pad` of `board` answers to, through its placement's path, with the name a
/// builder reads it by (`J1.2`).
pub(super) fn sheet_pin_of(
    session: &Session,
    board: &BoardFile,
    pad: &PadRef,
) -> Result<(PinId, String), String> {
    let sheet = super::circuit::sheet(session)?;
    let pin = sheet.pins_on(board)?.pin(pad).cloned().ok_or_else(|| {
        format!(
            "pad {} of placement {} answers to no sheet pin on this hierarchy",
            pad.pad, pad.footprint
        )
    })?;
    let label = sheet.label(&pin).ok_or_else(|| {
        format!("the sheet has no symbol {} for pad {}", pin.symbol, pad.pad)
    })?;
    Ok((pin, label))
}

/// The selected board pad, when the selection is a pad of `path`.
fn selected_pad(shared: &Shared, path: &str) -> Option<PadRef> {
    match shared.selected()?.key {
        ObjectKey::BoardPad {
            board,
            footprint,
            pad,
        } if board == path => Some(PadRef { footprint, pad }),
        _ => None,
    }
}

/// The selected terminal on `board`: every pad of the function the one selection names, a pad of
/// this board (`path`) or a sheet pin of a part placed on it, with the line that states it.
/// `Err` says why a selection that should name a terminal names none.
pub(super) fn selected_terminal(
    files: &BTreeMap<String, Vec<u8>>,
    selected: Option<&ObjectKey>,
    path: &str,
    board: &BoardFile,
) -> Result<Option<(Vec<PadRef>, String)>, String> {
    if !matches!(selected, Some(ObjectKey::SheetPin { .. }))
        && !matches!(selected, Some(ObjectKey::BoardPad { board: on, .. }) if on == path)
    {
        return Ok(None);
    }
    let sheet = ProjectSheet::read(files)?;
    let mapped = sheet.pins_on(board)?;
    let id = match selected {
        Some(ObjectKey::BoardPad { footprint, pad, .. }) => {
            let at = PadRef { footprint: footprint.clone(), pad: pad.clone() };
            mapped.pin(&at).cloned().ok_or_else(|| {
                format!("No sheet terminal for {footprint} pad {pad}")
            })?
        }
        Some(ObjectKey::SheetPin { sheet_path, symbol, pin }) => {
            let pin = PinId { path: sheet_path.clone(), symbol: symbol.clone(), number: pin.clone() };
            let Some(id) = sheet.placed_pin(&pin) else { return Ok(None) };
            id.clone()
        }
        _ => return Ok(None),
    };
    let part = sheet.parts()?.into_iter()
        .find(|p| p.pins.get(&id.number) == Some(&id))
        .ok_or_else(|| format!("Missing component for {} pin {}", id.symbol, id.number))?;
    let number = &id.number;
    let terminal = local_terminal(files, &part.symbol, number)?.ok_or_else(|| {
        format!("{} {} has no terminal {number}", part.reference, part.symbol)
    })?;
    let Some(placement) = mapped.pad(&id).and_then(|p| board.placement(&p.footprint)) else {
        return Ok(Some((
            Vec::new(),
            format!("{} {} · not placed on this board", part.reference, terminal.line()),
        )));
    };
    let pads = terminal
        .pads
        .iter()
        .map(|pad| PadRef {
            footprint: placement.uuid.clone(),
            pad: pad.clone(),
        })
        .collect();
    Ok(Some((
        pads,
        format!(
            "{} {} · on the {}{}",
            part.reference,
            terminal.line(),
            placed(placement.side),
            if placement.mirror { ", flipped" } else { "" }
        ),
    )))
}

pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Board");

    // Add board from sheet: the stack, the outline and the footprints.
    let row = look::wrap_row(w, section);
    let stack = field(w, row, "Stack", "2", 40.);
    let width = field(w, row, "Board outline width", "60", 60.);
    let height = field(w, row, "Board outline height", "25", 60.);
    let footprints = field(w, row, "Footprints", "", 200.);
    {
        let v = view.clone();
        look::button(w, row, "Add board from sheet", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [stack, width, height, footprints].map(|f| look::field_text(w, f));
            let made = add_board(&shared.session.borrow(), &t);
            match made {
                Err(why) => v.say(w, format!("No board was added: {why}")),
                Ok(preview) => {
                    let summary = format!(
                        "Board proposal · {} target(s) · {} finding(s) · {} conflict(s). Nothing \
                         is written until Accept board proposal; Board footprints then lists \
                         what was placed.",
                        preview.targets.len(),
                        preview.findings.len(),
                        preview.conflicts.len()
                    );
                    *shared.work.board.borrow_mut() = Some(preview);
                    shared.changed(w);
                    v.say(w, summary);
                }
            }
        });
    }

    // The board view, both faces.
    let drawing = w.image_canvas(DRAWING);
    let n = w.image(
        section,
        LayoutStyle::default().fixed(DRAWING[0] as f32, DRAWING[1] as f32),
        Visual::NONE,
        drawing,
        ImageFit::Fill,
    );
    w.semantics(
        n,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Image,
            name: Some("Board drawing".into()),
            ..Default::default()
        },
    );
    {
        let v = view.clone();
        w.effect(move |w| {
            let pixels = match v.shared(w) {
                Some(shared) => {
                    let _ = w.get(shared.turn);
                    match board_of(&shared) {
                        Some(Ok((path, _, board))) => {
                            let files = super::circuit::kicad_files(&shared.session.borrow());
                            let selected = shared.selected().map(|o| o.key);
                            let picked =
                                match selected_terminal(&files, selected.as_ref(), &path, &board) {
                                    Ok(Some((pads, _))) if !pads.is_empty() => pads,
                                    // A pad of a part the sheet does not resolve is still boxed.
                                    _ => selected_pad(&shared, &path).into_iter().collect(),
                                };
                            draw(&board, &picked)
                        }
                        _ => Canvas::new(DRAWING).done(),
                    }
                }
                None => Canvas::new(DRAWING).done(),
            };
            w.set_image_pixels(drawing, DRAWING, pixels);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                None => "no board yet · press Add board from sheet".to_owned(),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                Some(Ok((_, name, board))) => board_text(&name, &board),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board terminal", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(Ok((path, _, board))) = board_of(&shared) else {
                return Arc::from("no board yet");
            };
            let files = super::circuit::kicad_files(&shared.session.borrow());
            let selected = shared.selected().map(|o| o.key);
            Arc::from(
                match selected_terminal(&files, selected.as_ref(), &path, &board) {
                    Ok(Some((_, line))) => line,
                    Ok(None) => {
                        "none · pick a pad, or select a sheet pin of a placed part".to_owned()
                    }
                    Err(why) => format!("the selection names no terminal: {why}"),
                },
            )
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Finished board", move |w| {
            let Some(shared) = v.shared(w) else { return Arc::from("No project opened.") };
            let _ = w.get(shared.turn);
            Arc::from(the_board(&shared).and_then(|(_, _, board)| {
                let finished = lince_ecad::kicad::finished::Finished::read(&board, [0, 0])?;
                let mut lines = vec![finished.summary()];
                for part in board.placements() {
                    let frame = lince_ecad::kicad::finished::attachment(&finished.axes, part);
                    lines.push(format!("{} · {:?} · attachment {:?} nm · {}° · outward {:?}",
                        part.reference().unwrap_or(&part.uuid), frame.side, frame.at, frame.angle as f64 / 1000., frame.axes[2]));
                }
                Ok(lines.join("\n"))
            }).unwrap_or_else(|e| e))
        });
    }
    // The fabrication process the board is checked against, and the cross-section's planes.
    let row = look::wrap_row(w, section);
    let chosen_name = field(w, row, "Process", DEFAULT_PROCESS, 140.);
    {
        let v = view.clone();
        look::button(w, row, "Select process", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let name = look::field_text(w, chosen_name);
            let edit = select_process(&shared.session.borrow(), &name);
            match edit {
                Err(why) => v.say(w, format!("No process selected: {why}")),
                Ok(edit) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Select the {} process", name.trim()),
                    edit,
                ),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Fabrication process", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match chosen(&shared.session.borrow()) {
                Ok(chosen) => chosen.text(),
                Err(why) => format!("the selected process does not read: {why}"),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Stack and planes", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                Some(Ok((_, _, board))) => planes_text(&board),
                _ => "no board yet".to_owned(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Cross-section", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                Some(Ok((_, _, board))) => section_text(&board),
                _ => "no board yet".to_owned(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board footprints", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                Some(Ok((_, _, board))) => placed_text(&board),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                None => "no board yet".to_owned(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board frame", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                Some(Ok((_, _, board))) => frame_text(&board),
                _ => "no board yet".to_owned(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Copper check", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                None => "no board yet".to_owned(),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                Some(Ok((_, _, board))) => match super::circuit::sheet(&shared.session.borrow()) {
                    Ok(sheet) => copper_text(&sheet, &board),
                    Err(why) => format!("no sheet to compare with: {why}"),
                },
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Board bindings", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                None => "no board yet".to_owned(),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                Some(Ok((_, name, board))) => {
                    match lince_ailuros_project::bindings::for_sheet(
                        shared.session.borrow().sources(),
                    ) {
                        Ok(bindings) => bindings_text(&shared.session.borrow(), &bindings, &name, &board),
                        Err(why) => format!("the bindings cannot be read: {why}"),
                    }
                }
            })
        });
    }
    // The rule check and the delivery read the same staged board bytes the routing above edits,
    // each stamped with the one revision they were read from.
    let reports = Rc::new(RefCell::new(PanelReports::default()));
    for (index, label) in ["Board rules", "Board fabrication"].into_iter().enumerate() {
        let reports = reports.clone();
        let v = view.clone();
        look::status(w, section, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                None => "no board yet".to_owned(),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                Some(Ok((path, _, board))) => {
                    let session = shared.session.borrow();
                    let mut reports = reports.borrow_mut();
                    let lines = reports.read(&session, &path, &board);
                    format!("{} · {}", revision_of(&session, &path), lines[index])
                }
            })
        });
    }

    // Route a net across layers.
    let row = look::wrap_row(w, section);
    let net = field(w, row, "Net", "SENSE", 70.);
    let from = field(w, row, "From pad", "J1.2", 50.);
    let to = field(w, row, "To pad", "R1.2", 50.);
    let first = field(w, row, "First layer", "B.Cu", 60.);
    let last = field(w, row, "Last layer", "F.Cu", 60.);
    let via_x = field(w, row, "Via X", "", 50.);
    let via_y = field(w, row, "Via Y", "", 50.);
    let track = field(w, row, "Track width", "0.25", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Route net", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [net, from, to, first, last, via_x, via_y, track]
                .map(|f| look::field_text(w, f));
            let edits = (|| -> Result<_, String> {
                let (_, name, board) = the_board(&shared)?;
                let via = match (t[5].trim(), t[6].trim()) {
                    ("", "") => None,
                    (x, y) => Some([length("via x", x)?, length("via y", y)?]),
                };
                let request = RouteRequest {
                    net: if t[0].trim().is_empty() {
                        // Bench proposals can assign a generated name. Resolve it from the pad
                        // and let route_net verify both endpoints and both layers as usual.
                        let (part, pad) = lince_ecad::kicad::new_board::board_pad(&board, t[1].trim())?;
                        part.nets.get(&pad.number).cloned()
                            .ok_or_else(|| format!("{} has no assigned net", t[1].trim()))?
                    } else {
                        t[0].trim().to_owned()
                    },
                    from: t[1].trim().to_owned(),
                    to: t[2].trim().to_owned(),
                    layers: (t[3].trim().to_owned(), t[4].trim().to_owned()),
                    via,
                    width: length("track width", &t[7])?,
                };
                let edits = route_net(&board, &name, &request, &mut Identities::fresh())?;
                Ok((request, edits))
            })();
            match edits {
                Err(why) => v.say(w, format!("Not routed: {why}")),
                Ok((route, edits)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Route {} from {} to {}", route.net, route.from, route.to),
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    {
        // Route by selecting: the picked pad to the nearest pad of its net its copper does not
        // reach, or every remaining connection of the selected track's net or of the Net typed.
        let v = view.clone();
        look::button(w, row, "Route selection", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [named, wide] = [net, track].map(|f| look::field_text(w, f));
            let routed = (|| -> Result<_, String> {
                let (path, name, board) = the_board(&shared)?;
                let selected = shared.selected().map(|o| o.key);
                route_selection(
                    &board,
                    &name,
                    &path,
                    selected.as_ref(),
                    &named,
                    length("track width", &wide)?,
                    &mut Identities::fresh(),
                )
            })();
            match routed {
                Err(why) => v.say(w, format!("Not routed: {why}")),
                Ok((edits, said)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &said,
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove via", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [via_x, via_y].map(|f| look::field_text(w, f));
            let removed = the_board(&shared).and_then(|(_, name, board)| {
                let at = [length("via x", &t[0])?, length("via y", &t[1])?];
                remove_via(&board, &name, at)
            });
            match removed {
                Err(why) => v.say(w, format!("No via removed: {why}")),
                Ok((edit, which)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Remove {which}"),
                    Edit::Sheet(edit),
                ),
            }
        });
    }

    // Lay one free track: the bridge a builder draws, or a repair.
    let row = look::wrap_row(w, section);
    let ends = [
        field(w, row, "Track from X", "", 50.),
        field(w, row, "Track from Y", "", 50.),
        field(w, row, "Track to X", "", 50.),
        field(w, row, "Track to Y", "", 50.),
    ];
    let grid = field(w, row, "Snap grid", SNAP_GRID, 50.);
    {
        let v = view.clone();
        look::button(w, row, "Add track", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = ends.map(|f| look::field_text(w, f));
            let [named, layer, wide, spacing] =
                [net, first, track, grid].map(|f| look::field_text(w, f));
            let laid = the_board(&shared).and_then(|(_, name, board)| {
                // Each end is caught by a pad, a via or a track end near it, else by the grid.
                let ends = [
                    snapped(
                        &board,
                        [length("track from x", &t[0])?, length("track from y", &t[1])?],
                        layer.trim(),
                        &spacing,
                    )?
                    .at,
                    snapped(
                        &board,
                        [length("track to x", &t[2])?, length("track to y", &t[3])?],
                        layer.trim(),
                        &spacing,
                    )?
                    .at,
                ];
                let width = length("track width", &wide)?;
                let edit = add_track(
                    &board,
                    &name,
                    ends,
                    layer.trim(),
                    &named,
                    width,
                    &mut Identities::fresh(),
                )?;
                Ok((edit, ends))
            });
            match laid {
                Err(why) => v.say(w, format!("No track added: {why}")),
                Ok((edit, [a, b])) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Add a {} track on {} from ({}, {}) to ({}, {}) mm",
                        named.trim(),
                        layer.trim(),
                        nm_to_mm(a[0]),
                        nm_to_mm(a[1]),
                        nm_to_mm(b[0]),
                        nm_to_mm(b[1])
                    ),
                    Edit::Sheet(edit),
                ),
            }
        });
    }

    // Pick a track or a via, then lock, unlock, remove, bend, drag or push aside it or its whole
    // route; each is one guarded edit the project's Undo takes back whole.
    let row = look::wrap_row(w, section);
    let track_x = field(w, row, "Track X", "", 50.);
    let track_y = field(w, row, "Track Y", "", 50.);
    let track_layer = field(w, row, "Track layer", "", 50.);
    let scope = field(w, row, "Scope", "track", 50.);
    let to_x = field(w, row, "To X", "", 50.);
    let to_y = field(w, row, "To Y", "", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Pick track", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [track_x, track_y, track_layer].map(|f| look::field_text(w, f));
            let picked = (|| -> Result<(ObjectRef, String), String> {
                let (path, _, board) = the_board(&shared)?;
                let at = [length("track x", &t[0])?, length("track y", &t[1])?];
                let (uuid, words) = pick_track(&board, at, &t[2])?;
                let object = ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Electronics,
                    ObjectKey::Copper { board: path, uuid },
                )
                .map_err(|e| e.to_string())?;
                Ok((object, words))
            })();
            match picked {
                Err(why) => v.say(w, format!("Nothing picked: {why}")),
                Ok((object, words)) => {
                    shared.select(w, Some(object));
                    v.say(w, format!("Picked {words}."));
                }
            }
        });
    }
    for op in [
        TrackOp::Lock,
        TrackOp::Unlock,
        TrackOp::Remove,
        TrackOp::Bend,
        TrackOp::Drag,
        TrackOp::Push,
    ] {
        let v = view.clone();
        look::button(w, row, op.label(), move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [gx, gy, layer, scoped, tx, ty, spacing] =
                [track_x, track_y, track_layer, scope, to_x, to_y, grid]
                    .map(|f| look::field_text(w, f));
            let typed = TrackTyped {
                grab: [gx, gy],
                layer,
                scope: scoped,
                to: [tx, ty],
                grid: spacing,
            };
            let made = (|| -> Result<_, String> {
                let (path, name, board) = the_board(&shared)?;
                let uuid = selected_copper(&shared, &path)
                    .ok_or("pick a track or a via first, with Pick track")?;
                track_op(op, &board, &name, &uuid, &typed, &mut Identities::fresh())
            })();
            match made {
                Err(why) => v.say(w, format!("{} refused: {why}", op.label())),
                Ok((edits, said)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &said,
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }

    // Copper pours with thermal reliefs, and keepouts.
    let row = look::wrap_row(w, section);
    let pour_net = field(w, row, "Pour net", "RET", 60.);
    let pour_layers = field(w, row, "Pour layers", "F.Cu", 70.);
    let pour_shape = field(w, row, "Pour shape", "0,0; 40,25", 140.);
    let forbid = field(w, row, "Forbid", "tracks, vias, pours", 140.);
    for (label, keep) in [("Add pour", false), ("Add keepout", true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [named, layers, shape, forbids] =
                [pour_net, pour_layers, pour_shape, forbid].map(|f| look::field_text(w, f));
            let made = the_board(&shared).and_then(|(_, name, board)| {
                let mut ids = Identities::fresh();
                if keep {
                    add_keepout(&board, &name, &layers, &shape, &forbids, &mut ids)
                } else {
                    add_pour(&board, &name, &named, &layers, &shape, &mut ids)
                }
            });
            let what = if keep {
                format!("Add a keepout on {} forbidding {}", layers.trim(), forbids.trim())
            } else {
                format!("Pour {} on {}", named.trim(), layers.trim())
            };
            match made {
                Err(why) => v.say(w, format!("{label} refused: {why}")),
                Ok(edits) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &what,
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Refill pours", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let made = the_board(&shared).and_then(|(_, name, board)| refill_pours(&board, &name));
            match made {
                Err(why) => v.say(w, format!("Not refilled: {why}")),
                Ok((edits, said)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &said,
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    {
        // The zone whose outline holds the Track X, Track Y point.
        let v = view.clone();
        look::button(w, row, "Remove zone", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [track_x, track_y].map(|f| look::field_text(w, f));
            let made = the_board(&shared).and_then(|(_, name, board)| {
                let at = [length("track x", &t[0])?, length("track y", &t[1])?];
                remove_zone(&board, &name, at)
            });
            match made {
                Err(why) => v.say(w, format!("No zone removed: {why}")),
                Ok((edits, what)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Remove {what}"),
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    for (label, of) in [
        (
            "Remaining connections",
            tracks::remaining_text as fn(&BoardFile) -> String,
        ),
        ("Pours", |board: &BoardFile| pour::pours_text(board, ROUTER.edge)),
    ] {
        let v = view.clone();
        look::status(w, section, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match board_of(&shared) {
                None => "no board yet".to_owned(),
                Some(Err(why)) => format!("the board cannot be read: {why}"),
                Some(Ok((_, _, board))) => of(&board),
            })
        });
    }

    // Pick a pad on either face, flip a part, and jump to the sheet pin.
    let row = look::wrap_row(w, section);
    let pick_x = field(w, row, "Pick X", "", 50.);
    let pick_y = field(w, row, "Pick Y", "", 50.);
    let side = field(w, row, "Face", "front", 50.);
    let part = field(w, row, "Part", "", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Pick pad", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [pick_x, pick_y, side].map(|f| look::field_text(w, f));
            let picked = (|| -> Result<(ObjectRef, String), String> {
                let (path, _, board) = the_board(&shared)?;
                let at = [length("pick x", &t[0])?, length("pick y", &t[1])?];
                let side = match t[2].trim() {
                    "front" => Side::Top,
                    "back" => Side::Bottom,
                    other => return Err(format!("the face {other:?} is front or back")),
                };
                let found = pick_pad(&board, at, side)?.ok_or_else(|| {
                    format!(
                        "no pad on the {} at ({}, {}) mm",
                        face(side),
                        nm_to_mm(at[0]),
                        nm_to_mm(at[1])
                    )
                })?;
                let net = board
                    .placement(&found.0)
                    .and_then(|p| p.nets.get(&found.1).cloned())
                    .unwrap_or_else(|| "no net".to_owned());
                let object = ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Electronics,
                    ObjectKey::BoardPad {
                        board: path,
                        footprint: found.0,
                        pad: found.1.clone(),
                    },
                )
                .map_err(|e| e.to_string())?;
                Ok((
                    object,
                    format!(
                        "Picked {}.{} on the {}, net {net}. Jump to sheet pin follows it to the \
                         sheet.",
                        found.2,
                        found.1,
                        face(side)
                    ),
                ))
            })();
            match picked {
                Err(why) => v.say(w, format!("Nothing picked: {why}")),
                Ok((object, said)) => {
                    shared.select(w, Some(object));
                    v.say(w, said);
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Flip part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reference = look::field_text(w, part).trim().to_owned();
            let flip = the_board(&shared)
                .and_then(|(_, name, board)| flip_part(&board, &name, &reference));
            match flip {
                Err(why) => v.say(w, format!("Not flipped: {why}")),
                Ok((onto, edit)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Flip {reference} onto the {}", placed(onto)),
                    Edit::Sheet(edit),
                ),
            }
        });
    }
    {
        let row = look::wrap_row(w, section);
        let move_x = field(w, row, "Move X", "", 50.);
        let move_y = field(w, row, "Move Y", "", 50.);
        let turn = field(w, row, "Turn", "", 50.);
        let v = view.clone();
        look::button(w, row, "Move part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reference = look::field_text(w, part).trim().to_owned();
            let typed = [move_x, move_y, turn].map(|f| look::field_text(w, f));
            let moved = the_board(&shared).and_then(|(_, name, board)| {
                let to = [length("move x", &typed[0])?, length("move y", &typed[1])?];
                let edits = match typed[2].trim().trim_end_matches('°').trim() {
                    "" => move_part(&board, &name, &reference, to)?,
                    degrees => {
                        let mdeg = lince_ecad::kicad::deg_to_mdeg(degrees, "turn")?;
                        pose_part(&board, &name, &reference, to, mdeg)?
                    }
                };
                Ok((edits, to))
            });
            match moved {
                Err(why) => v.say(w, format!("Not moved: {why}")),
                Ok((edits, to)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Move {reference} to ({}, {}) mm",
                        nm_to_mm(to[0]),
                        nm_to_mm(to[1])
                    ),
                    Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                ),
            }
        });
    }
    {
        // Draw the board's shape: its outline, its cutouts and its mounting holes.
        let row = look::wrap_row(w, section);
        let shape = field(w, row, "Shape", "0,0; 40,0; 40,25; 0,25", 160.);
        for (label, cut) in [("Draw outline", false), ("Add cutout", true)] {
            let v = view.clone();
            look::button(w, row, label, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let typed = look::field_text(w, shape);
                let drawn = the_board(&shared).and_then(|(_, name, board)| {
                    let shape = typed_shape(&typed)?;
                    let mut ids = Identities::fresh();
                    if cut {
                        add_cutout(&board, &name, shape, &mut ids).map(|e| vec![e])
                    } else {
                        draw_outline(&board, &name, shape, &mut ids)
                    }
                });
                let what = if cut { "Cut out" } else { "Draw the outline" };
                match drawn {
                    Err(why) => v.say(w, format!("Not drawn: {why}")),
                    Ok(edits) => super::apply_edit(
                        w,
                        &v,
                        &shared,
                        &format!("{what} {}", typed.trim()),
                        Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                    ),
                }
            });
        }
        let hole_x = field(w, row, "Hole X", "", 50.);
        let hole_y = field(w, row, "Hole Y", "", 50.);
        let drill = field(w, row, "Hole drill", "3.2", 50.);
        {
            let v = view.clone();
            look::button(w, row, "Remove cutout", move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let typed = [hole_x, hole_y].map(|f| look::field_text(w, f));
                let removed = the_board(&shared).and_then(|(_, name, board)| {
                    let at = [length("hole x", &typed[0])?, length("hole y", &typed[1])?];
                    remove_cutout(&board, &name, at)
                });
                match removed {
                    Err(why) => v.say(w, format!("Not removed: {why}")),
                    Ok(edits) => super::apply_edit(
                        w,
                        &v,
                        &shared,
                        &format!(
                            "Remove the cutout at ({}, {}) mm",
                            typed[0].trim(),
                            typed[1].trim()
                        ),
                        Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                    ),
                }
            });
        }
        let v = view.clone();
        look::button(w, row, "Add mounting hole", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [hole_x, hole_y, drill].map(|f| look::field_text(w, f));
            let added = the_board(&shared).and_then(|(_, name, board)| {
                let at = [length("hole x", &typed[0])?, length("hole y", &typed[1])?];
                let d = length("hole drill", &typed[2])?;
                add_mounting_hole(&board, &name, at, d, &mut Identities::fresh())
            });
            match added {
                Err(why) => v.say(w, format!("Not added: {why}")),
                Ok((edit, reference)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Add mounting hole {reference} of {} mm at ({}, {}) mm",
                        typed[2].trim(),
                        typed[0].trim(),
                        typed[1].trim()
                    ),
                    Edit::Sheet(edit),
                ),
            }
        });
    }
    {
        // Bring the board to the sheet: preview what changed, then accept it as one guarded
        // edit or carry a swap the board made back to the sheet instead.
        let row = look::wrap_row(w, section);
        let held: Rc<RefCell<Option<Held>>> = Rc::default();
        let shown = w.signal(0u64);
        let bump = move |w: &mut World| {
            let n = w.peek(shown).unwrap_or(0);
            w.set(shown, n.wrapping_add(1));
        };
        {
            let (v, held) = (view.clone(), held.clone());
            look::button(w, row, "Preview sheet changes", move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let proposed = propose_update(&shared.session.borrow());
                bump(w);
                match proposed {
                    Err(why) => {
                        *held.borrow_mut() = None;
                        v.say(w, format!("No proposal: {why}"));
                    }
                    Ok(next) => {
                        let said = update_text(&next);
                        *held.borrow_mut() = Some(next);
                        v.say(w, format!("Sheet changes: {said}"));
                    }
                }
            });
        }
        {
            let (v, held) = (view.clone(), held.clone());
            look::button(w, row, "Accept sheet changes", move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let Some(mut current) = held.borrow_mut().take() else {
                    return v.say(w, "Preview sheet changes first.");
                };
                let stale = outdated(&current, &shared.session.borrow());
                bump(w);
                if let Some(why) = stale {
                    let said = why.join("; ");
                    current.conflicts = why;
                    *held.borrow_mut() = Some(current);
                    return v.say(w, format!("Outdated proposal, not applied: {said}. Preview again."));
                }
                if current.proposal.is_empty() {
                    return v.say(w, "The board already agrees with the sheet.");
                }
                let count = current.proposal.items.len();
                super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Update the board from the sheet: {count} change(s)"),
                    Edit::Batch(current.proposal.edits.into_iter().map(Edit::Sheet).collect()),
                );
            });
        }
        {
            let (v, held) = (view.clone(), held.clone());
            look::button(w, row, "Back-annotate swaps", move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                let Some(mut current) = held.borrow_mut().take() else {
                    return v.say(w, "Preview sheet changes first.");
                };
                let (stale, edits) = {
                    let session = shared.session.borrow();
                    let stale = outdated(&current, &session);
                    let edits = back_annotation(&session, &current);
                    (stale, edits)
                };
                bump(w);
                if let Some(why) = stale {
                    let said = why.join("; ");
                    current.conflicts = why;
                    *held.borrow_mut() = Some(current);
                    return v.say(w, format!("Outdated proposal, not carried back: {said}."));
                }
                match edits {
                    Err(why) => {
                        *held.borrow_mut() = Some(current);
                        v.say(w, format!("Not carried back: {why}"));
                    }
                    Ok(edits) => {
                        let named: Vec<String> = current
                            .proposal
                            .swaps
                            .iter()
                            .map(|s| format!("{0}.{1} ⇄ {0}.{2}", s.reference, s.pads[0], s.pads[1]))
                            .collect();
                        super::apply_edit(
                            w,
                            &v,
                            &shared,
                            &format!("Back-annotate the swap {}", named.join(", ")),
                            Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
                        );
                    }
                }
            });
        }
        look::status(w, section, "Sheet changes", move |w| {
            let _ = w.get(shown);
            Arc::from(match held.borrow().as_ref() {
                None => "no proposal: press Preview sheet changes".to_owned(),
                Some(h) => update_text(h),
            })
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Jump to sheet pin", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let jumped = (|| -> Result<(ObjectRef, String), String> {
                let (path, _, board) = the_board(&shared)?;
                let pad = selected_pad(&shared, &path)
                    .ok_or("select a pad of the board first, with Pick pad")?;
                let (pin, label) = sheet_pin_of(&shared.session.borrow(), &board, &pad)?;
                let object = ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Electronics,
                    ObjectKey::SheetPin {
                        sheet_path: pin.path.clone(),
                        symbol: pin.symbol.clone(),
                        pin: pin.number.clone(),
                    },
                )
                .map_err(|e| e.to_string())?;
                Ok((object, label))
            })();
            match jumped {
                Err(why) => v.say(w, format!("No jump: {why}")),
                Ok((object, label)) => {
                    shared.select(w, Some(object));
                    v.say(w, format!("Selected sheet pin {label}, the pin the picked pad answers to."));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Open 05 beside the board", move |w| {
            super::assembly::open_beside_board(w, &v);
        });
    }
}

/// The edit that turns part `reference` of `board` (the KiCad file `name`) over onto the other
/// face through the KiCad writer's own flip, and the face it lands on.
pub(super) fn flip_part(
    board: &BoardFile,
    name: &str,
    reference: &str,
) -> Result<(Placed, kicad_edit::Edit), String> {
    let placement = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(reference))
        .ok_or_else(|| format!("the board has no part {reference:?}"))?;
    let onto = match placement.side {
        Placed::Front => Placed::Back,
        Placed::Back => Placed::Front,
    };
    Ok((
        onto,
        kicad_edit::Edit {
            file: name.to_owned(),
            target: Target::Placement {
                uuid: placement.uuid.clone(),
            },
            change: Change::flip(placement.at, placement.rotation_mdeg, onto),
        },
    ))
}

/// The edit that removes the via whose land covers `at` on `board` (the KiCad file `name`), and
/// the via it removes in words (`the SENSE via at (16, 7.54) mm`). Refused when no via covers
/// `at`.
pub(super) fn remove_via(
    board: &BoardFile,
    name: &str,
    at: Point,
) -> Result<(kicad_edit::Edit, String), String> {
    let covers = |centre: Point, size: i64| {
        let (dx, dy) = (
            i128::from(centre[0]) - i128::from(at[0]),
            i128::from(centre[1]) - i128::from(at[1]),
        );
        let r = i128::from(size) / 2;
        dx * dx + dy * dy <= r * r
    };
    let via = board
        .vias()
        .iter()
        .find(|v| covers(v.at, v.size))
        .ok_or_else(|| {
            format!(
                "no via at ({}, {}) mm",
                nm_to_mm(at[0]),
                nm_to_mm(at[1])
            )
        })?;
    Ok((
        kicad_edit::Edit {
            file: name.to_owned(),
            target: Target::Via {
                uuid: via.uuid.clone(),
            },
            change: Change::RemoveVia,
        },
        format!(
            "the {} via at ({}, {}) mm",
            via.net.as_deref().unwrap_or("unnamed"),
            nm_to_mm(via.at[0]),
            nm_to_mm(via.at[1])
        ),
    ))
}

/// The edit that lays one track on `board` (the KiCad file `name`) between its two `ends` on
/// `layer`, written with the net name `net` and `width` nm wide. The name is what the file says,
/// not what the copper joins: a track named SENSE laid onto RET is still a short in
/// [`copper_text`]. Refused when its ends are one point, off the outline or in a cutout, its
/// layer is not copper of this board, its width is out of range or it names no net.
pub(super) fn add_track(
    board: &BoardFile,
    name: &str,
    ends: [Point; 2],
    layer: &str,
    net: &str,
    width: i64,
    ids: &mut Identities,
) -> Result<kicad_edit::Edit, String> {
    let [start, end] = ends;
    if start == end {
        return Err("a track has two different ends".to_owned());
    }
    if !(MIN_TRACK..=MAX_TRACK).contains(&width) {
        return Err(format!(
            "a track is {} to {} mm wide",
            nm_to_mm(MIN_TRACK),
            nm_to_mm(MAX_TRACK)
        ));
    }
    let copper = board.copper_layers();
    if !copper.iter().any(|c| c == layer) {
        return Err(format!(
            "{layer} is not a copper layer of this board; its stack is {}",
            copper.join(", ")
        ));
    }
    let (outline, cutouts) = frame::outline(board)?;
    for p in [start, end] {
        if !outline.contains(p) || cutouts.iter().any(|c| c.contains(p)) {
            return Err(format!(
                "({}, {}) mm is off the board outline",
                nm_to_mm(p[0]),
                nm_to_mm(p[1])
            ));
        }
    }
    let net = net.trim();
    if net.is_empty() {
        return Err("a track carries the name of a net; give the Net".to_owned());
    }
    Ok(kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddSegment {
            start,
            end,
            width,
            layer: layer.to_owned(),
            net: Some(net.to_owned()),
            uuid: ids.next(),
        },
    })
}

/// The limits the board editor routes, pushes aside and pours by: [`LIMITS`]' clearance between
/// nets and to an unplated hole, and its distance from the edge.
pub(super) const ROUTER: tracks::Rules = tracks::Rules {
    clearance: LIMITS.clearance,
    edge: LIMITS.edge,
};

/// The snap grid a typed point falls on when no pad, via or track end catches it, mm: every
/// coordinate of the divider (a 2.54 mm pitch) lies on it.
const SNAP_GRID: &str = "0.02";

/// The track or via the one selection names on board `path`, by its identity.
fn selected_copper(shared: &Shared, path: &str) -> Option<String> {
    match shared.selected()?.key {
        ObjectKey::Copper { board, uuid } if board == path => Some(uuid),
        _ => None,
    }
}

/// `at` as `snap` catches it on `layer` (any copper layer when blank) and the typed `grid` in mm
/// ([`tracks::snap`]).
pub(super) fn snapped(
    board: &BoardFile,
    at: Point,
    layer: &str,
    grid: &str,
) -> Result<tracks::Snapped, String> {
    let grid = length("snap grid", grid)?;
    let layer = layer.trim();
    tracks::snap(board, at, (!layer.is_empty()).then_some(layer), grid)
}

/// `Route selection`: the selected pad routed to the nearest pad of its net its copper does not
/// reach yet ([`tracks::route_pad`]); with a track or via selected, or else the typed `net`, every
/// remaining connection of that net ([`tracks::route_net`]). The edits and what was laid.
pub(super) fn route_selection(
    board: &BoardFile,
    name: &str,
    path: &str,
    selected: Option<&ObjectKey>,
    net: &str,
    width: i64,
    ids: &mut Identities,
) -> Result<(Vec<kicad_edit::Edit>, String), String> {
    // Removing a track or undoing its creation leaves the shared selection
    // pointing at its old identity. Only a *present* track or via can take
    // precedence over the Net field. A present item with no net must refuse.
    let net_of = |uuid: &str| {
        board
            .segments()
            .iter()
            .find(|s| s.uuid == uuid)
            .map(|s| s.net.clone())
            .or_else(|| {
                board
                    .vias()
                    .iter()
                    .find(|v| v.uuid == uuid)
                    .map(|v| v.net.clone())
            })
    };
    let net = match selected {
        Some(ObjectKey::BoardPad {
            board: on,
            footprint,
            pad,
        }) if on == path => {
            let pad = PadRef {
                footprint: footprint.clone(),
                pad: pad.clone(),
            };
            return tracks::route_pad(board, name, &pad, width, ROUTER, ids)
                .map(|(edits, said)| (edits, format!("Route {said}")));
        }
        Some(ObjectKey::Copper { board: on, uuid }) if on == path => match net_of(uuid) {
            Some(Some(name)) if !name.trim().is_empty() => name,
            Some(_) => return Err("the selected copper carries no net to route".to_owned()),
            None if net.trim().is_empty() => {
                return Err("the picked track or via is gone; pick another or name the Net to route".to_owned());
            }
            None => net.trim().to_owned(),
        },
        _ if net.trim().is_empty() => {
            return Err("select a pad or a track, or name the Net to route".to_owned());
        }
        _ => net.trim().to_owned(),
    };
    let (edits, lines) = tracks::route_net(board, name, &net, width, ROUTER, ids)?;
    Ok((edits, format!("Route {}", lines.join("; "))))
}

/// The track or via under `at` on `layer` (any copper layer when blank): its identity and what
/// it is.
pub(super) fn pick_track(
    board: &BoardFile,
    at: Point,
    layer: &str,
) -> Result<(String, String), String> {
    let layer = layer.trim();
    let item = tracks::copper_at(board, at, (!layer.is_empty()).then_some(layer))?;
    let uuid = match item {
        lince_ecad::kicad::board::ItemRef::Segment(u)
        | lince_ecad::kicad::board::ItemRef::Via(u)
        | lince_ecad::kicad::board::ItemRef::Arc(u) => u,
        _ => return Err("only a track or a via is picked here".to_owned()),
    };
    let words = tracks::named(board, &uuid);
    Ok((uuid, words))
}

/// What a track button does to the picked track, via or route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrackOp {
    Lock,
    Unlock,
    Remove,
    Bend,
    Drag,
    Push,
}

impl TrackOp {
    fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock track",
            Self::Unlock => "Unlock track",
            Self::Remove => "Remove track",
            Self::Bend => "Bend track",
            Self::Drag => "Drag track",
            Self::Push => "Push aside",
        }
    }
}

/// The track row as typed: the point a track was picked at (`Track X`, `Track Y`), its `Track
/// layer`, the `Scope` (`track` or `route`), the point it is bent or dragged to (`To X`, `To Y`)
/// and the `Snap grid` in mm.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TrackTyped {
    pub grab: [String; 2],
    pub layer: String,
    pub scope: String,
    pub to: [String; 2],
    pub grid: String,
}

/// The edits one track button makes on the track or via `uuid` of `board` (the KiCad file
/// `name`), and the words for them: lock or unlock it or its whole route, remove it or its route,
/// bend it at the snapped `To` point, drag it, its via or its route from the `Track` point to the
/// snapped `To` point, or push aside what comes within clearance of it ([`tracks`]).
pub(super) fn track_op(
    op: TrackOp,
    board: &BoardFile,
    name: &str,
    uuid: &str,
    typed: &TrackTyped,
    ids: &mut Identities,
) -> Result<(Vec<kicad_edit::Edit>, String), String> {
    let scope = tracks::Scope::parse(&typed.scope)?;
    let what = tracks::named(board, uuid);
    let point = |p: &[String; 2], whence: &str| -> Result<Point, String> {
        Ok([
            length(&format!("{whence} x"), &p[0])?,
            length(&format!("{whence} y"), &p[1])?,
        ])
    };
    let pushed = |said: Vec<String>| {
        if said.is_empty() {
            String::new()
        } else {
            format!("; {}", said.join("; "))
        }
    };
    match op {
        TrackOp::Lock | TrackOp::Unlock => {
            let edits = tracks::set_locked(board, name, uuid, scope, op == TrackOp::Lock)?;
            let n = edits.len();
            let verb = if op == TrackOp::Lock { "Lock" } else { "Unlock" };
            Ok((edits, format!("{verb} {n} item(s): {what}")))
        }
        TrackOp::Remove => {
            let (edits, n) = tracks::remove(board, name, uuid, scope, ROUTER)?;
            Ok((edits, format!("Remove {n} item(s): {what}")))
        }
        TrackOp::Bend => {
            let at = snapped(board, point(&typed.to, "to")?, &typed.layer, &typed.grid)?;
            let (edits, said) = tracks::bend(board, name, uuid, at.at, ROUTER, ids)?;
            Ok((
                edits,
                format!(
                    "Bend {what} at ({}, {}) mm, caught by {}{}",
                    nm_to_mm(at.at[0]),
                    nm_to_mm(at.at[1]),
                    at.by,
                    pushed(said)
                ),
            ))
        }
        TrackOp::Drag => {
            let grab = point(&typed.grab, "track")?;
            let to = snapped(board, point(&typed.to, "to")?, &typed.layer, &typed.grid)?;
            let (edits, said) =
                tracks::drag(board, name, uuid, scope, grab, to.at, ROUTER, ids)?;
            Ok((
                edits,
                format!(
                    "Drag {what} to ({}, {}) mm, caught by {}{}",
                    nm_to_mm(to.at[0]),
                    nm_to_mm(to.at[1]),
                    to.by,
                    pushed(said)
                ),
            ))
        }
        TrackOp::Push => {
            let (edits, said) = tracks::push(board, name, uuid, scope, ROUTER, ids)?;
            Ok((edits, format!("Push aside from {what}{}", pushed(said))))
        }
    }
}

/// The copper layers a typed `Pour layers` names: `all`, or layer names separated by commas.
fn zone_layers(board: &BoardFile, text: &str) -> Result<Vec<String>, String> {
    let copper = board.copper_layers();
    if text.trim() == "all" {
        return Ok(copper);
    }
    let named: Vec<String> = text
        .split(',')
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    if named.is_empty() {
        return Err("name the copper layers, such as F.Cu, or all".to_owned());
    }
    if let Some(stray) = named.iter().find(|l| !copper.contains(l)) {
        return Err(format!(
            "{stray} is not a copper layer of this board; its stack is {}",
            copper.join(", ")
        ));
    }
    Ok(named)
}

/// The outline of a typed shape as a zone takes it: a rectangle's four corners, a polygon's
/// points, or a circle as 48 points on it.
fn zone_outline(shape: &EdgeShape) -> Vec<Point> {
    match shape {
        EdgeShape::Rect { start, end } => {
            vec![*start, [end[0], start[1]], *end, [start[0], end[1]]]
        }
        EdgeShape::Circle { center, radius } => (0..48_i32)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::PI / 24.0;
                let r = *radius as f64;
                [
                    center[0] + (r * a.cos()).round() as i64,
                    center[1] + (r * a.sin()).round() as i64,
                ]
            })
            .collect(),
        EdgeShape::Poly(points) => points.clone(),
    }
}

/// `Add pour`: a copper pour of `net` over the typed `Shape` on the typed layers, filled as KiCad
/// fills it ([`pour`]), with every other pour refilled around it. Refused when no pad carries the
/// net, a layer is not copper or the shape encloses nothing.
pub(super) fn add_pour(
    board: &BoardFile,
    name: &str,
    net: &str,
    layers: &str,
    shape: &str,
    ids: &mut Identities,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let net = net.trim();
    if net.is_empty() {
        return Err("a pour carries a net; give the Pour net".to_owned());
    }
    if !board.placements().iter().any(|p| p.nets.values().any(|n| n == net)) {
        return Err(format!("no pad of this board carries {net}, so a pour of it joins nothing"));
    }
    let zone = pour::ZoneDraft {
        net: Some(net.to_owned()),
        layers: zone_layers(board, layers)?,
        outline: zone_outline(&typed_shape(shape)?),
        keepout: None,
        settings: PourSettings::default(),
        fills: Vec::new(),
    };
    let edit = kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddZone {
            zone,
            uuid: ids.next(),
        },
    };
    pour::with_refill(board, name, vec![edit], ROUTER.edge)
}

/// `Add keepout`: a rule area over the typed `Shape` on the typed layers that forbids what
/// `Forbid` lists (`tracks`, `vias`, `pads`, `pours`, `footprints`, separated by commas), with
/// every pour refilled clear of it.
pub(super) fn add_keepout(
    board: &BoardFile,
    name: &str,
    layers: &str,
    shape: &str,
    forbid: &str,
    ids: &mut Identities,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let mut keepout = Keepout::default();
    for word in forbid.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        match word {
            "tracks" => keepout.tracks = true,
            "vias" => keepout.vias = true,
            "pads" => keepout.pads = true,
            "pours" => keepout.copperpour = true,
            "footprints" => keepout.footprints = true,
            other => {
                return Err(format!(
                    "a keepout forbids tracks, vias, pads, pours or footprints, not {other:?}"
                ));
            }
        }
    }
    if keepout == Keepout::default() {
        return Err("a keepout forbids something; list it in Forbid".to_owned());
    }
    let zone = pour::ZoneDraft {
        net: None,
        layers: zone_layers(board, layers)?,
        outline: zone_outline(&typed_shape(shape)?),
        keepout: Some(keepout),
        settings: PourSettings::default(),
        fills: Vec::new(),
    };
    let edit = kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddZone {
            zone,
            uuid: ids.next(),
        },
    };
    pour::with_refill(board, name, vec![edit], ROUTER.edge)
}

/// `Remove zone`: the smallest pour or keepout whose outline holds `at`, with the pours
/// refilled, and what it was. Refused when none holds it or it is locked.
pub(super) fn remove_zone(
    board: &BoardFile,
    name: &str,
    at: Point,
) -> Result<(Vec<kicad_edit::Edit>, String), String> {
    // The smallest zone holding the point: a keepout drawn over a pour is found inside it.
    let contour = |z: &lince_ecad::kicad::board::Zone| frame::Contour {
        points: z.outline.clone(),
        items: Vec::new(),
    };
    let zone = board
        .zones()
        .iter()
        .filter(|z| contour(z).contains(at))
        .min_by_key(|z| contour(z).area())
        .ok_or_else(|| {
            format!(
                "no pour or keepout holds ({}, {}) mm",
                nm_to_mm(at[0]),
                nm_to_mm(at[1])
            )
        })?;
    let what = match (&zone.keepout, &zone.net) {
        (Some(_), _) => format!("the keepout on {}", zone.layers.join(", ")),
        (None, net) => format!(
            "the {} pour on {}",
            net.as_deref().unwrap_or("unnamed"),
            zone.layers.join(", ")
        ),
    };
    if zone.locked {
        return Err(format!("{what} is locked"));
    }
    let edit = kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Zone {
            uuid: zone.uuid.clone(),
        },
        change: Change::RemoveZone,
    };
    Ok((pour::with_refill(board, name, vec![edit], ROUTER.edge)?, what))
}

/// `Refill pours`: every pour whose fill no longer matches its copper, filled afresh. Refused
/// when every fill already matches.
pub(super) fn refill_pours(
    board: &BoardFile,
    name: &str,
) -> Result<(Vec<kicad_edit::Edit>, String), String> {
    let (edits, all) = pour::refill(board, name, ROUTER.edge)?;
    if edits.is_empty() {
        return Err(if all.is_empty() {
            "the board has no pour".to_owned()
        } else {
            "every pour's fill already matches its copper".to_owned()
        });
    }
    let said: Vec<String> = all
        .iter()
        .filter(|r| r.changed)
        .map(|r| {
            let rects: usize = r.layers.iter().map(|(_, n)| n).sum();
            format!("{} in {rects} rectangle(s)", r.net)
        })
        .collect();
    Ok((edits, format!("Refill {}", said.join(", "))))
}

/// `pads` by the name a builder reads them by (`J1.2`), sorted and joined.
fn pad_labels<'a>(board: &BoardFile, pads: impl IntoIterator<Item = &'a PadRef>) -> String {
    let mut labels: Vec<String> = pads
        .into_iter()
        .map(|pad| {
            let reference = board
                .placement(&pad.footprint)
                .and_then(|p| p.reference())
                .unwrap_or("?");
            format!("{reference}.{}", pad.pad)
        })
        .collect();
    labels.sort();
    labels.join(", ")
}

/// The board's copper against the sheet ([`BoardFile::compare_checked`]): every pad found by its
/// sheet terminal's identity, every group found from what the copper touches, so no net name
/// written on a track or a pad decides anything. Each open names the pieces of copper its pads
/// land on (`J1.2 | R1.2, R2.1`); each short the pads one piece joins across sheet nets. With no
/// difference, the groups the copper forms.
pub(super) fn copper_text(sheet: &ProjectSheet, board: &BoardFile) -> String {
    let checked = (|| -> Result<_, String> {
        Ok((board.compare_project(sheet)?, board.islands()?))
    })();
    let (found, islands) = match checked {
        Ok(both) => both,
        Err(why) => return format!("its copper cannot be read: {why}"),
    };
    if found.is_empty() {
        let mut groups: Vec<String> = islands
            .iter()
            .filter(|i| !i.pads.is_empty())
            .map(|i| pad_labels(board, &i.pads))
            .collect();
        groups.sort();
        return format!(
            "agrees with the sheet · the copper forms {} group(s): {}",
            groups.len(),
            groups.join(" · ")
        );
    }
    let lines: Vec<String> = found
        .iter()
        .map(|d| match d.kind {
            DiscrepancyKind::Short => format!(
                "short: {} share one piece of copper across sheet nets {}",
                pad_labels(board, &d.pads),
                d.nets.join(", ")
            ),
            DiscrepancyKind::Open => {
                let mut pieces: Vec<String> = islands
                    .iter()
                    .filter(|i| d.pads.iter().any(|p| i.pads.contains(p)))
                    .map(|i| pad_labels(board, i.pads.iter().filter(|p| d.pads.contains(*p))))
                    .collect();
                pieces.sort();
                format!(
                    "open: sheet net {} lands on {} pieces of copper: {}",
                    d.nets.join(", "),
                    pieces.len(),
                    pieces.join(" | ")
                )
            }
            DiscrepancyKind::Unrouted if d.pads.is_empty() => d.nets.join(", "),
            DiscrepancyKind::Unrouted => format!(
                "unrouted: {} on sheet net {} reach no copper beyond their pads",
                pad_labels(board, &d.pads),
                d.nets.join(", ")
            ),
        })
        .collect();
    format!("{} difference(s) from the sheet · {}", lines.len(), lines.join(" · "))
}

/// Where each hardware binding lands on `board` (the KiCad file `name`), found from its sheet
/// terminal (symbol UUID and pin) alone, and whether the layout fields it stored still name that
/// pad (`head-test.sense → J1.2 on the front · stored pad agrees`). A stored footprint or pad this
/// board no longer carries is named, not silently followed.
pub(super) fn bindings_text(session: &Session, bindings: &Bindings, name: &str, board: &BoardFile) -> String {
    let sheet = match super::circuit::sheet(session) {
        Ok(sheet) => sheet,
        Err(e) => return format!("The sheet cannot be read · {e}"),
    };
    let mapped = match sheet.pins_on(board) {
        Ok(pins) => pins,
        Err(e) => return e,
    };
    let mut lines = Vec::new();
    for b in bindings.records() {
        let port = format!("{}.{}", b.occurrence, b.port);
        let Some(id) = b.sheet_pin() else {
            lines.push(format!("{port} → no sheet pin yet"));
            continue;
        };
        let (symbol, pin) = (&id.symbol, &id.number);
        let found = sheet.placed_pin(&id)
            .and_then(|pin| mapped.pad(pin).cloned())
            .and_then(|pad| Some((board.placement(&pad.footprint)?, pad)));
        let Some((placement, pad)) = found else {
            lines.push(format!("{port} → pin {pin} of symbol {symbol} has no pad on {name}"));
            continue;
        };
        let pad_uuid = placement
            .footprint
            .pad(&pad.pad)
            .and_then(|p| p.uuid.as_deref());
        let stored = if !b.has_layout() {
            "no layout stored yet".to_owned()
        } else if b.board.as_deref() != Some(name) {
            format!(
                "stored for {}, not this board",
                b.board.as_deref().unwrap_or("no board")
            )
        } else if b.footprint_uuid.as_deref() != Some(placement.uuid.as_str()) {
            format!(
                "its stored footprint {} is not this placement: rebind it",
                b.footprint_uuid.as_deref().unwrap_or("none")
            )
        } else if pad_uuid.is_some_and(|u| b.pad_uuids.iter().any(|s| s == u)) {
            "stored pad agrees".to_owned()
        } else {
            "its stored pads are not this pad: rebind it".to_owned()
        };
        lines.push(format!(
            "{port} → {}.{} on the {} · {stored}",
            placement.reference().unwrap_or("?"),
            pad.pad,
            placed(placement.side)
        ));
    }
    if lines.is_empty() {
        "no binding".to_owned()
    } else {
        lines.join(" · ")
    }
}

/// A sheet-to-board proposal held between `Preview sheet changes` and `Accept sheet changes`,
/// with the project revision it was read from: the board's and every sheet's digest.
pub(super) struct Held {
    proposal: update::Proposal,
    board_path: String,
    board_digest: String,
    sheets: BTreeMap<String, String>,
    /// Why it was refused as outdated, once it was.
    conflicts: Vec<String>,
}

/// The project's KiCad files by their name inside the KiCad project.
fn kicad_files(session: &Session) -> BTreeMap<String, Vec<u8>> {
    session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect()
}

/// Every sheet's digest, by member path.
fn sheet_digests(session: &Session) -> BTreeMap<String, String> {
    session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with(ELECTRONICS) && path.ends_with(".kicad_sch"))
        .map(|(path, staged)| (path.clone(), staged.digest.clone()))
        .collect()
}

/// What bringing the project's board to its sheet would change ([`update::propose`]), read from
/// the session's staged files, with the revision it was read from.
pub(super) fn propose_update(session: &Session) -> Result<Held, String> {
    let (path, staged) = session
        .sources()
        .iter()
        .find(|(p, _)| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))
        .ok_or("this project has no board yet: press Add board from sheet first")?;
    let name = &path[ELECTRONICS.len()..];
    let board = BoardFile::parse(name, &staged.bytes)?;
    let wanted = update::wanted(&kicad_files(session))?;
    let proposal = update::propose(&board, name, &wanted, &mut Identities::fresh())?;
    Ok(Held {
        proposal,
        board_path: path.clone(),
        board_digest: staged.digest.clone(),
        sheets: sheet_digests(session),
        conflicts: Vec::new(),
    })
}

/// A held proposal as `Sheet changes` states it: why it was refused if it was, every change,
/// what it keeps, and each swap that can be carried back to the sheet instead.
pub(super) fn update_text(held: &Held) -> String {
    let p = &held.proposal;
    let mut parts = Vec::new();
    if !held.conflicts.is_empty() {
        parts.push(format!(
            "outdated, not applied: {}; preview again",
            held.conflicts.join("; ")
        ));
    }
    if p.is_empty() {
        parts.push("the board agrees with the sheet".to_owned());
    } else {
        let items: Vec<String> = p.items.iter().map(ToString::to_string).collect();
        parts.push(format!("{} change(s): {}", items.len(), items.join(" · ")));
    }
    parts.push(format!(
        "keeps {} placement(s), {} track(s), {} via(s)",
        p.kept.placements, p.kept.tracks, p.kept.vias
    ));
    for s in &p.swaps {
        parts.push(format!(
            "{0}.{1} and {0}.{2} are swapped on the board: Back-annotate swaps keeps it on the \
             sheet instead",
            s.reference, s.pads[0], s.pads[1]
        ));
    }
    parts.join(" · ")
}

/// Why `held` no longer applies to `session`, every conflicting edit named
/// ([`update::Proposal::conflicts`]); `None` while the board and the sheets are the ones it read.
pub(super) fn outdated(held: &Held, session: &Session) -> Option<Vec<String>> {
    let mut why = Vec::new();
    if sheet_digests(session) != held.sheets {
        why.push("the sheet changed since the proposal".to_owned());
    }
    match session.sources().get(&held.board_path) {
        None => why.push("the board was removed since the proposal".to_owned()),
        Some(staged) if staged.digest != held.board_digest => {
            let name = &held.board_path[ELECTRONICS.len()..];
            match BoardFile::parse(name, &staged.bytes) {
                Ok(now) => {
                    let conflicts = held.proposal.conflicts(&now);
                    if conflicts.is_empty() {
                        why.push(
                            "the board changed since the proposal, in objects it does not edit"
                                .to_owned(),
                        );
                    }
                    why.extend(conflicts);
                }
                Err(e) => why.push(format!("the board cannot be read: {e}")),
            }
        }
        Some(_) => {}
    }
    (!why.is_empty()).then_some(why)
}

/// The sheet edits that carry every swap of `held` back to the sheet ([`update::back_annotate`]).
pub(super) fn back_annotation(
    session: &Session,
    held: &Held,
) -> Result<Vec<kicad_edit::Edit>, String> {
    if held.proposal.swaps.is_empty() {
        return Err("the proposal holds no swap of the board's to carry back".to_owned());
    }
    let files = kicad_files(session);
    held.proposal
        .swaps
        .iter()
        .map(|swap| update::back_annotate(&files, swap))
        .collect()
}

/// The rule limits the board editor checks against until a fabrication profile is selected (11,
/// "Apply the selected fabrication limits"): 0.2 mm clearance and track, a 0.25 mm drill, a
/// 0.1 mm annular ring and 0.3 mm from the edge, the limits the B43 Board rules bench checks.
pub(super) const LIMITS: rules::Limits = rules::Limits {
    clearance: 200_000,
    min_width: 200_000,
    min_drill: 250_000,
    min_ring: 100_000,
    edge: lince_ecad::kicad::finished::POUR_EDGE,
};

/// The one project revision the board's checks are read from: the saved revision the draft is
/// based on (none for a draft never saved), the draft's generation and the digest of the board's
/// staged bytes. Routing, the rule check and the delivery all read those bytes, so two results
/// with one stamp are of one board.
pub(super) fn revision_of(session: &Session, path: &str) -> String {
    let base = session
        .base()
        .map_or_else(|| "never saved".to_owned(), |r| format!("revision {r}"));
    let digest = session
        .sources()
        .get(path)
        .map_or("absent", |s| s.digest.get(..12).unwrap_or(s.digest.as_str()));
    format!(
        "{base}, draft {} · {path} {digest}",
        session.generation().0
    )
}

/// The process a project checks its board against when it selects none: the editor's own
/// limits ([`LIMITS`]) are this preset's.
pub(super) const DEFAULT_PROCESS: &str = "2-layer standard";

/// The fabrication process the board is checked against, and whether the project selects it.
pub(super) struct Chosen {
    pub(super) process: Process,
    /// The `.kicad_pro` that selects it, or `None` when the editor's default stands in.
    pub(super) from: Option<String>,
}

impl Chosen {
    pub(super) fn text(&self) -> String {
        match &self.from {
            Some(path) => format!("selected in {path}: {}", self.process.text()),
            None => format!(
                "none selected; checked against the editor's default, {}",
                self.process.text()
            ),
        }
    }
}

/// The session's KiCad project file: its member path and parsed file.
fn project_file(session: &Session) -> Option<Result<(String, ProjectFile), String>> {
    let (path, staged) = session
        .sources()
        .iter()
        .find(|(p, _)| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pro"))?;
    Some(ProjectFile::parse(&path[ELECTRONICS.len()..], &staged.bytes).map(|f| (path.clone(), f)))
}

/// The process the project's `.kicad_pro` selects ([`process::selected`]), else
/// [`DEFAULT_PROCESS`].
pub(super) fn chosen(session: &Session) -> Result<Chosen, String> {
    if let Some(found) = project_file(session) {
        let (path, file) = found?;
        if let Some(process) = process::selected(&file)? {
            return Ok(Chosen {
                process,
                from: Some(path),
            });
        }
    }
    Ok(Chosen {
        process: process::preset(DEFAULT_PROCESS)?,
        from: None,
    })
}

/// `Select process`: the preset named `name` written into the project's `.kicad_pro`, under the
/// keys KiCad's own rule check reads ([`process::select`]), as one guarded edit.
pub(super) fn select_process(session: &Session, name: &str) -> Result<Edit, String> {
    let chosen = process::preset(name)?;
    let (path, mut file) = project_file(session)
        .ok_or("the project has no .kicad_pro to keep the selection in")??;
    process::select(&mut file, &chosen)?;
    Ok(Edit::Source {
        path,
        bytes: file.write(),
    })
}

/// The length and differential pair constraints the project's `.kicad_dru` states for `board`'s
/// nets ([`Constraints::read`]); none when it has no such file, and the reason as an unread
/// constraint when the file does not read.
pub(super) fn constraints(session: &Session, board: &BoardFile) -> Constraints {
    let Some((path, staged)) = session
        .sources()
        .iter()
        .find(|(p, _)| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_dru"))
    else {
        return Constraints::default();
    };
    let nets: std::collections::BTreeSet<String> = board
        .placements()
        .iter()
        .flat_map(|p| p.nets.values().cloned())
        .chain(board.segments().iter().filter_map(|s| s.net.clone()))
        .chain(board.vias().iter().filter_map(|v| v.net.clone()))
        .chain(board.zones().iter().filter_map(|z| z.net.clone()))
        .filter(|n| !n.is_empty())
        .collect();
    match RulesFile::parse(&path[ELECTRONICS.len()..], &staged.bytes) {
        Ok(file) => Constraints::read(file.parsed(), &nets),
        Err(why) => Constraints {
            unread: vec![format!("{path} does not read: {why}")],
            ..Constraints::default()
        },
    }
}

/// The cross-section with its permittivities, then every track with the reference planes beside
/// it and the impedance they set ([`lince_ecad::rules::stack::references`]).
pub(super) fn planes_text(board: &BoardFile) -> String {
    let read = (|| -> Result<String, String> {
        let layout = layout::copper(board)?;
        let stack = layout::stack(board)?;
        let tracks = lince_ecad::rules::stack::references(&layout.design, &layout.layers, &stack)?;
        let each: Vec<String> = tracks
            .iter()
            .map(|t| {
                let planes: Vec<String> = [&t.above, &t.below]
                    .into_iter()
                    .flatten()
                    .map(|p| format!("{} on {} {} mm away", p.net, p.layer, nm_to_mm(p.height)))
                    .collect();
                let planes = if planes.is_empty() {
                    "no plane".to_owned()
                } else {
                    planes.join(" and ")
                };
                let impedance = match &t.impedance {
                    Ok(ohms) => format!("{ohms:.1} Ω"),
                    Err(why) => why.clone(),
                };
                format!("{} on {}, {} mm: {planes}; {impedance}", t.net, t.layer, nm_to_mm(t.width))
            })
            .collect();
        Ok(format!(
            "{} mm: {} · {} track(s){}{}",
            nm_to_mm(stack.thickness()),
            stack.text(),
            tracks.len(),
            if each.is_empty() { "" } else { ": " },
            each.join(" · ")
        ))
    })();
    read.unwrap_or_else(|why| format!("not read: {why}"))
}

/// What keeps `board` (the member `path`) from release to the chosen process ([`chosen`]): each
/// thing the process cannot make, named. Read by the delivery (19) before it publishes.
pub(crate) fn release_blocks(session: &Session, board: &BoardFile, path: &str) -> Vec<String> {
    let chosen = match chosen(session) {
        Ok(chosen) => chosen,
        Err(why) => return vec![format!("fabrication: the selected process does not read: {why}")],
    };
    let omitted = omitted_parts(board);
    let checked = lince_ecad::kicad::finished::Finished::read(board, [0, 0])
        .and_then(|physical| fabrication::shop::prepare(
            &physical, &chosen.process, &constraints(session,board), &omitted,
        ));
    match checked {
        Ok(job) => job.blocks.into_iter().map(|why| format!("fabrication: {path}: {why}")).collect(),
        Err(why) => vec![format!("fabrication: {path} was not checked: {why}")],
    }
}

/// `Board rules`: the rule check of `board` against the process the project selects, with the
/// constraints its `.kicad_dru` states ([`rules_report`]).
#[cfg(test)]
fn session_rules(session: &Session, board: &BoardFile) -> String {
    match chosen(session) {
        Ok(chosen) => rules_report(board, &chosen, &constraints(session, board)),
        Err(why) => format!("not checked: the selected process does not read: {why}"),
    }
}

/// The editor also refreshes on selection and view changes. Recheck only
/// when an input changes, and always render the current revision stamp.
/// Publication and receipt independently check their own board bytes.
#[derive(Default)]
struct PanelReports {
    inputs: Vec<(String, String)>,
    lines: [String; 2],
}

impl PanelReports {
    fn read(&mut self, session: &Session, path: &str, board: &BoardFile) -> &[String; 2] {
        let inputs: Vec<_> = session.sources().iter()
            .filter(|(p, _)| p.as_str() == path || (p.starts_with(ELECTRONICS)
                && (p.ends_with(".kicad_pro") || p.ends_with(".kicad_dru"))))
            .map(|(p, source)| (p.clone(), source.digest.clone()))
            .collect();
        if self.inputs != inputs {
            self.lines = match chosen(session) {
                Ok(chosen) => {
                    let rules = constraints(session, board);
                    [
                        rules_report(board, &chosen, &rules),
                        fabrication_report(board, &chosen.process, &rules),
                    ]
                }
                Err(why) => [
                    format!("not checked: the selected process does not read: {why}"),
                    format!("not delivered: the selected process does not read: {why}"),
                ],
            };
            self.inputs = inputs;
        }
        &self.lines
    }
}

/// The rule check of `board` against [`DEFAULT_PROCESS`] with no stated constraints
/// ([`rules_report`]): what `Board rules` states for a project that selects no process.
#[cfg(test)]
pub(super) fn rules_text(board: &BoardFile) -> String {
    match process::preset(DEFAULT_PROCESS) {
        Ok(process) => rules_report(
            board,
            &Chosen {
                process,
                from: None,
            },
            &Constraints::default(),
        ),
        Err(why) => format!("not checked: {why}"),
    }
}

/// Include the actual contour, holes and process limits used by the shop.
/// A non-plated hole is a mechanical feature, never a copper terminal.
fn omitted_parts(board: &BoardFile) -> std::collections::BTreeSet<String> {
    board.placements().iter()
        .filter(|p| !super::delivery::fitted(board, p))
        .map(|p| p.uuid.clone())
        .collect()
}

fn shape_text(frame: &frame::Frame) -> String {
    let holes = frame.holes.iter().filter(|h| !h.plated).count();
    format!(
        "{} outline vertices, {} cutout(s), {holes} unplated drill(s)",
        frame.outline.points.len(), frame.cutouts.len(),
    )
}

pub(super) fn rules_report(board: &BoardFile, chosen: &Chosen, constraints: &Constraints) -> String {
    let checked = (|| -> Result<_, String> {
        let physical = lince_ecad::kicad::finished::Finished::read(board, [0, 0])?;
        let checked = fabrication::shop::inspect(
            &physical, &chosen.process, constraints, &omitted_parts(board),
        )?;
        Ok((checked, shape_text(&physical.frame)))
    })();
    let (inspection, shape) = match checked {
        Ok(both) => both,
        Err(why) => return format!("not checked: {why}"),
    };
    let checked = inspection.rules;
    let report = &checked.report;
    let design = inspection.doc.design();
    let name = |object: &Object| match object {
        Object::Pin(pin) => design
            .instances
            .get(&pin.instance)
            .and_then(|i| {
                let terminal = design.parts.get(&i.part)?.terminals.get(&pin.terminal)?;
                Some(format!("{}.{}", i.label, terminal.pad))
            })
            .unwrap_or_else(|| format!("pin {}:{}", pin.instance, pin.terminal)),
        Object::Copper(id) => match design.board.copper.get(id).and_then(|c| c.uuid.as_ref()) {
            Some(uuid) => format!("copper {uuid}"),
            None => format!("copper {id}"),
        },
    };
    let limits = chosen.process.text();
    let mut tail = format!(" · {shape}");
    if !inspection.native.is_empty() {
        tail.push_str(&format!(" · physical findings: {}", inspection.native.join(" · ")));
    }
    if !checked.unsupported.is_empty() {
        let what: Vec<&str> = checked.unsupported.iter().map(|u| u.what.as_str()).collect();
        tail.push_str(&format!(" · cannot make: {}", what.join(" · ")));
    }
    if !constraints.unread.is_empty() {
        tail.push_str(&format!(" · not read: {}", constraints.unread.join(" · ")));
    }
    if report.findings.is_empty() {
        return if inspection.native.is_empty() && checked.unsupported.is_empty() && constraints.unread.is_empty() {
            format!("passes {limits}{tail}")
        } else {
            format!("blocked for {limits}{tail}")
        };
    }
    let findings: Vec<String> = report
        .findings
        .iter()
        .map(|f| {
            let objects: Vec<String> = f.objects.iter().map(&name).collect();
            let nets = if f.nets.is_empty() {
                String::new()
            } else {
                format!(" ({})", f.nets.join(", "))
            };
            let measured = match (f.measured_nm, f.limit_nm) {
                (Some(m), Some(l)) => format!(", {:.3} mm against {} mm", m / 1e6, nm_to_mm(l)),
                _ => String::new(),
            };
            format!(
                "{:?} at ({}, {}) mm: {}{nets}{measured}",
                f.rule,
                nm_to_mm(f.location[0]),
                nm_to_mm(f.location[1]),
                objects.join(", ")
            )
        })
        .collect();
    format!(
        "{} finding(s) against {limits}: {}{tail}",
        findings.len(),
        findings.join(" · ")
    )
}

/// Validate the shop output with the independent reader, including the
/// delivered drill centres, plating, slot angles and Edge.Cuts. Keep the
/// separate fabrication files and their review where they represent the
/// board exactly. Never export a bounding rectangle in place of a profile.
fn fabrication_report(board: &BoardFile, process: &Process, constraints: &Constraints) -> String {
    let delivered = (|| -> Result<String, String> {
        let physical = lince_ecad::kicad::finished::Finished::read(board, [0, 0])?;
        let omitted = omitted_parts(board);
        let job = fabrication::shop::prepare(&physical, process, constraints, &omitted)?;
        let read = fabrication_review::readback_ipc2581(
            &job.xml, fabrication_review::ReadLimits::default(),
        )?;
        let holes = read.drills.iter().filter(|(_, _, plated, _, _)| !*plated)
            .map(|([x, y], hole, _, _, _)| {
                let kind = if hole.routed() { "slot" } else { "hole" };
                format!("{kind} width {} mm at ({}, {}) mm", nm_to_mm(hole.drill()), nm_to_mm(*x), nm_to_mm(-*y))
            })
            .collect::<Vec<_>>();
        let mut native = format!(
            "IPC-2581C read back · {} · {} drill(s) · {} copper group(s)",
            shape_text(&physical.frame), read.drills.len(), read.groups.len(),
        );
        for hole in holes {
            native.push_str(&format!(" · unplated {hole}"));
        }
        if job.blocks.is_empty() {
            fabrication_review::shop::received_with_constraints(
                &job.xml, &physical, process, constraints, &omitted,
            )?;
        } else {
            native.push_str(&format!(" · release blocked: {}", job.blocks.join(" · ")));
        }
        let layout = match physical.fabrication() {
            Ok(layout) => layout,
            Err(why) => return Ok(format!("{native} · separate files unavailable: {why}")),
        };
        let doc = Document::new(1, layout.design)?;
        let files = fabrication::export_stack(&doc, doc.revision(), &layout.layers)?;
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        let review = fabrication_review::compare(&doc, &files)
            .map_err(|why| format!("{} file(s) written, read back refused: {why}", files.len()))?;
        Ok(format!(
            "{} file(s): {} · read back: {} package(s), {} hole(s), {} terminal(s), {} net(s), {} \
             mask opening(s) · {native}",
            files.len(),
            names.join(", "),
            review.packages,
            review.holes,
            review.terminals,
            review.nets,
            review.mask_openings
        ))
    })();
    delivered.unwrap_or_else(|why| format!("not delivered: {why}"))
}

#[cfg(test)]
fn fabrication_text(board: &BoardFile) -> String {
    fabrication_report(board, &process::preset(DEFAULT_PROCESS).unwrap(), &Constraints::default())
}

/// A closed shape typed in millimetres: two `x, y` corners separated by `;` for a rectangle, three
/// or more for a polygon in drawing order, or `circle x, y, r`.
pub(super) fn typed_shape(text: &str) -> Result<EdgeShape, String> {
    let text = text.trim();
    let point = |pair: &str| -> Result<Point, String> {
        let (x, y) = pair
            .split_once(',')
            .ok_or_else(|| format!("{pair:?} is not written x, y"))?;
        Ok([length("x", x)?, length("y", y)?])
    };
    if let Some(rest) = text.strip_prefix("circle") {
        let fields: Vec<&str> = rest.split(',').collect();
        let [x, y, r] = fields[..] else {
            return Err(format!("a circle is written circle x, y, r, not {text:?}"));
        };
        return Ok(EdgeShape::Circle {
            center: [length("x", x)?, length("y", y)?],
            radius: length("radius", r)?,
        });
    }
    let corners = text
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(point)
        .collect::<Result<Vec<Point>, String>>()?;
    match corners.len() {
        2 => Ok(EdgeShape::Rect {
            start: corners[0],
            end: corners[1],
        }),
        n if n >= 3 => Ok(EdgeShape::Poly(corners)),
        n => Err(format!(
            "a shape is two corners, three or more points, or a circle; {n} point(s) given"
        )),
    }
}

/// The contour `shape` encloses, for testing what falls inside it: a rectangle's four corners, a
/// polygon's points, or a circle as 72 points on it.
fn contour_of(shape: &EdgeShape) -> frame::Contour {
    let points = match shape {
        EdgeShape::Rect { start, end } => {
            vec![*start, [end[0], start[1]], *end, [start[0], end[1]]]
        }
        EdgeShape::Circle { center, radius } => (0..72_i32)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::PI / 36.0;
                let r = *radius as f64;
                [
                    center[0] + (r * a.cos()).round() as i64,
                    center[1] + (r * a.sin()).round() as i64,
                ]
            })
            .collect(),
        EdgeShape::Poly(points) => points.clone(),
    };
    frame::Contour {
        points,
        items: Vec::new(),
    }
}

/// Every pad of `board` where it lands, named as a builder reads it (`J1.2`).
fn pads_on(board: &BoardFile) -> Vec<(String, Point)> {
    board
        .placements()
        .iter()
        .flat_map(|p| {
            let reference = p.reference().unwrap_or("?").to_owned();
            p.footprint
                .pads
                .iter()
                .map(move |pad| (format!("{reference}.{}", pad.number), p.pad_at(pad)))
        })
        .collect()
}

/// The removals of the board graphics that draw `contour`; refused when one is not a board
/// graphic with an identity (a footprint's own outline, say), which this editor does not remove.
fn removals(name: &str, contour: &frame::Contour) -> Result<Vec<kicad_edit::Edit>, String> {
    contour
        .items
        .iter()
        .map(|item| match item.split_once(' ') {
            Some((construct, uuid)) if construct.starts_with("gr_") && !uuid.starts_with("at ") => {
                Ok(kicad_edit::Edit {
                    file: name.to_owned(),
                    target: Target::Graphic {
                        uuid: uuid.to_owned(),
                    },
                    change: Change::RemoveGraphic,
                })
            }
            _ => Err(format!("it is drawn by {item}, which this editor does not remove")),
        })
        .collect()
}

/// The edits that replace the outline of `board` (the KiCad file `name`) with `shape`: every
/// board graphic of the old outline removed and the new one drawn on `Edge.Cuts`, one guarded
/// edit. Refused when a pad or a cutout would fall outside the new outline.
pub(super) fn draw_outline(
    board: &BoardFile,
    name: &str,
    shape: EdgeShape,
    ids: &mut Identities,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let (outline, cutouts) = frame::outline(board)?;
    let new = contour_of(&shape);
    if let Some((pad, at)) = pads_on(board).into_iter().find(|(_, at)| !new.contains(*at)) {
        return Err(format!(
            "{pad} at ({}, {}) mm would fall outside the new outline",
            nm_to_mm(at[0]),
            nm_to_mm(at[1])
        ));
    }
    if let Some(cut) = cutouts
        .iter()
        .find(|c| c.points.iter().any(|p| !new.contains(*p)))
    {
        return Err(format!(
            "the cutout drawn by {} would fall outside the new outline",
            cut.items.join(", ")
        ));
    }
    let mut edits =
        removals(name, &outline).map_err(|why| format!("the outline is not replaced: {why}"))?;
    edits.push(kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddEdgeCut {
            shape,
            uuid: ids.next(),
        },
    });
    Ok(edits)
}

/// The edit that cuts `shape` out of `board` (the KiCad file `name`). Refused when it is not
/// wholly inside the outline, when it meets another cutout, or when a pad, a track end or a via
/// would be cut away.
pub(super) fn add_cutout(
    board: &BoardFile,
    name: &str,
    shape: EdgeShape,
    ids: &mut Identities,
) -> Result<kicad_edit::Edit, String> {
    let (outline, cutouts) = frame::outline(board)?;
    let new = contour_of(&shape);
    if new.points.iter().any(|p| !outline.contains(*p)) {
        return Err("a cutout lies wholly inside the board outline".to_owned());
    }
    if let Some(cut) = cutouts.iter().find(|c| {
        c.points.iter().any(|p| new.contains(*p)) || new.points.iter().any(|p| c.contains(*p))
    }) {
        return Err(format!("it meets the cutout drawn by {}", cut.items.join(", ")));
    }
    let copper = pads_on(board)
        .into_iter()
        .chain(board.segments().iter().flat_map(|s| {
            [
                (format!("track {}", s.uuid), s.start),
                (format!("track {}", s.uuid), s.end),
            ]
        }))
        .chain(
            board
                .vias()
                .iter()
                .map(|v| (format!("via {}", v.uuid), v.at)),
        );
    for (what, at) in copper {
        if new.contains(at) {
            return Err(format!(
                "{what} at ({}, {}) mm would be cut away",
                nm_to_mm(at[0]),
                nm_to_mm(at[1])
            ));
        }
    }
    Ok(kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddEdgeCut {
            shape,
            uuid: ids.next(),
        },
    })
}

/// The edits that remove the cutout of `board` (the KiCad file `name`) that `at` lies in.
pub(super) fn remove_cutout(
    board: &BoardFile,
    name: &str,
    at: Point,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let (_, cutouts) = frame::outline(board)?;
    let cut = cutouts.iter().find(|c| c.contains(at)).ok_or_else(|| {
        format!(
            "no cutout at ({}, {}) mm",
            nm_to_mm(at[0]),
            nm_to_mm(at[1])
        )
    })?;
    removals(name, cut).map_err(|why| format!("the cutout is not removed: {why}"))
}

/// The edit that places an unplated mounting hole of `diameter` at `at` on `board` (the KiCad
/// file `name`), as KiCad's own `MountingHole` footprints are: one `np_thru_hole` pad, its size
/// its drill, numbered `""`, under the next free reference `H1`, `H2`, ... Refused when it is not
/// 0.5 to 10 mm across, not wholly on the board, or when it would cut into a pad or a via.
pub(super) fn add_mounting_hole(
    board: &BoardFile,
    name: &str,
    at: Point,
    diameter: i64,
    ids: &mut Identities,
) -> Result<(kicad_edit::Edit, String), String> {
    if !(500_000..=10_000_000).contains(&diameter) {
        return Err("a mounting hole is 0.5 to 10 mm across".to_owned());
    }
    let (outline, cutouts) = frame::outline(board)?;
    let r = diameter / 2;
    let rim = [
        at,
        [at[0] - r, at[1]],
        [at[0] + r, at[1]],
        [at[0], at[1] - r],
        [at[0], at[1] + r],
    ];
    if rim
        .iter()
        .any(|p| !outline.contains(*p) || cutouts.iter().any(|c| c.contains(*p)))
    {
        return Err(format!(
            "a hole of {} mm at ({}, {}) mm is not wholly on the board",
            nm_to_mm(diameter),
            nm_to_mm(at[0]),
            nm_to_mm(at[1])
        ));
    }
    let apart = |p: Point, reach: i64| {
        let (dx, dy) = (
            i128::from(p[0]) - i128::from(at[0]),
            i128::from(p[1]) - i128::from(at[1]),
        );
        let gap = i128::from(r) + i128::from(reach);
        dx * dx + dy * dy > gap * gap
    };
    for placement in board.placements() {
        for pad in &placement.footprint.pads {
            if !apart(placement.pad_at(pad), pad.size[0].max(pad.size[1]) / 2) {
                return Err(format!(
                    "it would cut into {}.{}",
                    placement.reference().unwrap_or("?"),
                    pad.number
                ));
            }
        }
    }
    if let Some(via) = board.vias().iter().find(|v| !apart(v.at, v.size / 2)) {
        return Err(format!("it would cut into via {}", via.uuid));
    }
    let reference = (1..)
        .map(|n| format!("H{n}"))
        .find(|h| {
            !board
                .placements()
                .iter()
                .any(|p| p.reference() == Some(h.as_str()))
        })
        .unwrap_or_else(|| "H".to_owned());
    let pad = Pad {
        number: String::new(),
        kind: PadKind::NpThruHole,
        shape: PadShape::Circle,
        at: [0, 0],
        rotation_mdeg: 0,
        size: [diameter, diameter],
        drill: Some(Drill {
            hole: DrillHole::Circle(diameter),
            offset: [0, 0],
        }),
        layers: vec!["*.Cu".to_owned(), "*.Mask".to_owned()],
        uuid: None,
        node: 0,
    };
    Ok((
        kicad_edit::Edit {
            file: name.to_owned(),
            target: Target::Root,
            change: Change::AddFootprint {
                lib_id: "Lince:MountingHole".to_owned(),
                uuid: ids.next(),
                at,
                rotation_mdeg: 0,
                side: Placed::Front,
                path: None,
                reference: reference.clone(),
                value: format!("MountingHole_{}mm", nm_to_mm(diameter)),
                pads: vec![pad],
            },
        },
        reference,
    ))
}

/// The edits that move part `reference` of `board` (the KiCad file `name`) to `to`, on the face
/// and at the turn it already has, with every track start on one of its pads ([`pose_part`]).
pub(super) fn move_part(
    board: &BoardFile,
    name: &str,
    reference: &str,
    to: Point,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let placement = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(reference))
        .ok_or_else(|| format!("the board has no part {reference:?}"))?;
    pose_part(board, name, reference, to, placement.rotation_mdeg)
}

/// The edits that set part `reference` of `board` (the KiCad file `name`) at `to`, turned to
/// `rotation_mdeg` (any angle) on the face it is on, with every track start on one of its pads:
/// a segment end that sits on a pad of the part, on a layer that pad reaches, moves to where that
/// pad lands and keeps its identity, width, layer and net (Divider, "Move J1 to (11, 5) and move
/// its three track starts with it"). The far end of each track stays where it is. The codec turns
/// the part's pads and texts with it ([`Change::MoveFootprint`]). Refused when the board has no
/// such part, or `to` is off the drawn outline or inside a cutout.
pub(super) fn pose_part(
    board: &BoardFile,
    name: &str,
    reference: &str,
    to: Point,
    rotation_mdeg: i32,
) -> Result<Vec<kicad_edit::Edit>, String> {
    let placement = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(reference))
        .ok_or_else(|| format!("the board has no part {reference:?}"))?;
    let (outline, cutouts) = frame::outline(board)?;
    if !outline.contains(to) {
        let [low, high] = outline.extent();
        return Err(format!(
            "({}, {}) mm is off the board outline ({}, {})–({}, {}) mm",
            nm_to_mm(to[0]),
            nm_to_mm(to[1]),
            nm_to_mm(low[0]),
            nm_to_mm(low[1]),
            nm_to_mm(high[0]),
            nm_to_mm(high[1])
        ));
    }
    if let Some(cut) = cutouts.iter().find(|c| c.contains(to)) {
        return Err(format!(
            "({}, {}) mm is in the cutout drawn by {}",
            nm_to_mm(to[0]),
            nm_to_mm(to[1]),
            cut.items.join(", ")
        ));
    }
    let rotation_mdeg = rotation_mdeg.rem_euclid(360_000);
    let mut edits = vec![kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Placement {
            uuid: placement.uuid.clone(),
        },
        change: Change::MoveFootprint {
            to,
            rotation_mdeg,
            side: placement.side,
        },
    }];
    // Where each pad lands at the new pose: the stored pad frame turned by the new angle.
    let copper = board.copper_layers();
    let landed = |point: Point, layer: &str| {
        placement
            .footprint
            .pads
            .iter()
            .find(|pad| {
                placement.pad_at(pad) == point
                    && pad.copper_layers(&copper).iter().any(|l| l == layer)
            })
            .map(|pad| {
                let spun = rotate(pad.at, rotation_mdeg);
                [to[0] + spun[0], to[1] + spun[1]]
            })
    };
    for segment in board.segments() {
        let (start, end) = (
            landed(segment.start, &segment.layer),
            landed(segment.end, &segment.layer),
        );
        if start.is_none() && end.is_none() {
            continue;
        }
        edits.push(kicad_edit::Edit {
            file: name.to_owned(),
            target: Target::Segment {
                uuid: segment.uuid.clone(),
            },
            change: Change::MoveSegment {
                start: start.unwrap_or(segment.start),
                end: end.unwrap_or(segment.end),
            },
        });
    }
    Ok(edits)
}

/// The board seen from the front (left) and from the back (right, mirrored left to right), with
/// every `picked` pad boxed on each face it is on. The outline and every cutout are drawn as the
/// frame chains them, and an unplated hole as a ring in the outline's colour on both faces. A
/// pour's outline is drawn in its face's colour, a keepout's in the outline's, and each remaining
/// connection as a straight green line from pad to pad.
pub(super) fn draw(board: &BoardFile, picked: &[PadRef]) -> Arc<[u8]> {
    let mut canvas = Canvas::new(DRAWING);
    let Ok((contour, cutouts)) = frame::outline(board) else {
        return canvas.done();
    };
    let [low, high] = contour.extent();
    let copper = board.copper_layers();
    let (front_layer, back_layer) = (
        copper.first().cloned().unwrap_or_default(),
        copper.last().cloned().unwrap_or_default(),
    );
    let left = tracks::remaining(board).unwrap_or_default();
    for (centre, layer, mirrored) in [(120, &front_layer, false), (360, &back_layer, true)] {
        let fit = Fit::new(low, high, [220., 180.], [centre, 100], false);
        let at = |p: Point| {
            let p = if mirrored {
                [low[0] + high[0] - p[0], p[1]]
            } else {
                p
            };
            fit.at(p)
        };
        for drawn in std::iter::once(&contour).chain(&cutouts) {
            let n = drawn.points.len();
            for k in 0..n {
                canvas.line(at(drawn.points[k]), at(drawn.points[(k + 1) % n]), EDGE);
            }
        }
        let colour = if mirrored { BACK } else { FRONT };
        for s in board.segments().iter().filter(|s| &s.layer == layer) {
            canvas.line(at(s.start), at(s.end), colour);
        }
        for via in board.vias() {
            let c = at(via.at);
            canvas.disc(c, fit.length(via.size / 2).max(2), colour, false);
            canvas.plot(c[0], c[1], colour);
        }
        // A pour's outline in the face's colour, a keepout's in the edge's.
        for zone in board.zones() {
            if !zone.copper_layers(&copper).contains(layer) {
                continue;
            }
            let ink = if zone.keepout.is_some() { EDGE } else { colour };
            let n = zone.outline.len();
            for k in 0..n {
                canvas.line(at(zone.outline[k]), at(zone.outline[(k + 1) % n]), ink);
            }
        }
        for c in &left {
            canvas.line(at(c.ends[0]), at(c.ends[1]), RATS);
        }
        for placement in board.placements() {
            for pad in &placement.footprint.pads {
                if matches!(pad.kind, PadKind::NpThruHole) {
                    let hole = pad.drill.map_or(pad.size[0], |d| d.extent());
                    let ring = fit.length(hole / 2).max(2);
                    canvas.disc(at(placement.pad_at(pad)), ring, EDGE, false);
                    continue;
                }
                let reaches = pad.copper_layers(&copper);
                if !reaches.contains(layer) {
                    continue;
                }
                let c = at(placement.pad_at(pad));
                let r = fit.length(pad.size[0].max(pad.size[1]) / 2).max(1);
                if pad.spans_all_copper() {
                    canvas.disc(c, r, colour, false);
                } else {
                    canvas.rect([c[0] - r, c[1] - r], [c[0] + r, c[1] + r], colour, true);
                }
                if picked
                    .iter()
                    .any(|p| p.footprint == placement.uuid && p.pad == pad.number)
                {
                    canvas.rect([c[0] - r - 3, c[1] - r - 3], [c[0] + r + 3, c[1] + r + 3], PICKED, false);
                }
            }
        }
    }
    canvas.done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Session;

    /// The divider's KiCad project without its board, from the published package.
    fn sheet_only() -> BTreeMap<String, Vec<u8>> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).expect("opens");
        let session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let mut files = super::super::circuit::kicad_files(&session);
        files.retain(|name, _| !name.ends_with(".kicad_pcb"));
        files
    }

    /// Apply `edit` to `session` as one guarded edit.
    fn apply(session: &mut Session, edit: Edit) {
        let preview = session.preview(&edit).unwrap();
        session.apply(preview).unwrap();
    }

    /// A blank project holding the published divider's library, with the divider drawn by the
    /// sheet tools where the published sheet draws it and its three nets labelled.
    fn drawn_divider() -> Session {
        use lince_ailuros_project::session::Seed;
        use lince_ecad::kicad::component::LibraryFiles;
        use lince_ecad::kicad::library_table::TableKind;
        use lince_ecad::kicad::symbol::definition_text;
        let published = sheet_only();
        let (mut session, _) = Session::new_project("Divider", Seed::Sheet).unwrap();

        // The published library: J1_Test and R_Test with their footprints.
        let library = LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .unwrap();
        let mut copies = Vec::new();
        for name in ["J1_Test", "R_Test"] {
            let definition =
                definition_text("Ailuros.kicad_sym", &published["Ailuros.kicad_sym"], name)
                    .unwrap();
            copies.push(kicad_edit::Edit {
                file: library.symbols.clone(),
                target: Target::Root,
                change: Change::CopyLibrarySymbol {
                    definition,
                    name: name.to_owned(),
                    footprint: format!("Ailuros:{name}"),
                },
            });
            let text = &published[&format!("Ailuros.pretty/{name}.kicad_mod")];
            copies.push(kicad_edit::Edit {
                file: library.footprint_file(name),
                target: Target::Root,
                change: Change::AddLibraryFootprint {
                    text: String::from_utf8(text.clone()).unwrap(),
                },
            });
        }
        for (needed, kind) in [
            (library.register_symbols, TableKind::Symbol),
            (library.register_footprints, TableKind::Footprint),
        ] {
            if needed {
                copies.push(kicad_edit::Edit {
                    file: kind.file().to_owned(),
                    target: Target::Root,
                    change: Change::RegisterLibrary { kind },
                });
            }
        }
        apply(&mut session, Edit::Batch(copies.into_iter().map(Edit::Sheet).collect()));

        // The divider drawn with the sheet tools, where the published sheet draws it.
        let mut ids = Identities::seeded("board-from-sheet");
        for (lib_id, reference, value, at) in [
            ("Ailuros:J1_Test", "J1", "J1_Test", [30_480_000, 50_800_000]),
            ("Ailuros:R_Test", "R1", "1k", [101_600_000, 44_450_000]),
            ("Ailuros:R_Test", "R2", "1k", [101_600_000, 57_150_000]),
        ] {
            let edit =
                super::super::sheet::place(&session, lib_id, reference, value, at, &mut ids)
                    .unwrap();
            apply(&mut session, Edit::Sheet(edit));
        }
        for (from, to) in [("J1.1", "R1.1"), ("J1.2", "R1.2"), ("R1.2", "R2.1"), ("J1.3", "R2.2")] {
            let edit = super::super::sheet::connect(&session, from, to, &mut ids).unwrap();
            apply(&mut session, Edit::Sheet(edit));
        }
        for (terminal, net) in [("J1.1", "VIN"), ("J1.2", "SENSE"), ("J1.3", "RET")] {
            let edit = super::super::sheet::label(&session, terminal, net, &mut ids).unwrap();
            apply(&mut session, Edit::Sheet(edit));
        }
        session
    }

    /// `Add board from sheet` on `session` with the typed fields, accepted as the Board proposal
    /// is: the board's member path and its name in the KiCad project.
    fn add_and_accept(session: &mut Session, typed: [&str; 4]) -> (String, String) {
        let preview =
            add_board(session, &typed.map(str::to_owned)).unwrap_or_else(|e| panic!("{e}"));
        session.apply(preview).unwrap_or_else(|e| panic!("{e:?}"));
        let path = session
            .sources()
            .keys()
            .find(|p| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))
            .cloned()
            .expect("the board is a member of the project");
        let name = path[ELECTRONICS.len()..].to_owned();
        (path, name)
    }

    /// The board view's words on a new two-layer divider board, worked out by hand: J1, R1 and R2
    /// in a row on the front, nothing joined; then a pick on the back finds nothing until R2 is
    /// flipped, and finds R2.1 once it is.
    #[test]
    fn the_board_view_states_faces_nets_and_section_and_picks_either_face() {
        let mut session = drawn_divider();
        let (path, file) = add_and_accept(&mut session, ["2", "40", "20", ""]);
        let board =
            BoardFile::parse(&file, session.bytes_of(&path).expect("the board")).expect("parsed");
        assert_eq!(
            board_text(&file, &board),
            format!(
                "{file} · 2 copper layers (F.Cu, B.Cu) · J1 front at (5.9, 7.46) mm, R1 front at \
                 (12.4, 11.27) mm, R2 front at (18.6, 11.27) mm · nets: RET open in 2 pieces, \
                 SENSE open in 3 pieces, VIN open in 2 pieces"
            )
        );
        assert_eq!(
            section_text(&board),
            "F.Cu 0.035 mm: no tracks · core 1.53 mm · B.Cu 0.035 mm: no tracks"
        );
        // The frame 05 and 19 share: the typed 40 × 20 mm rectangle, J1's three plated holes and
        // the three placements as written, all on the front at 0°.
        assert_eq!(
            frame_text(&board),
            "outline 40 × 20 mm over 4 point(s), no cutout · 3 hole(s): 3 plated pad hole(s), 0 \
             unplated, 0 via(s) · 3 placement(s): J1 front 0°, R1 front 0°, R2 front 0°"
        );
        let at = [mm_to_nm("18.6", "x").expect("x"), mm_to_nm("11.27", "y").expect("y")];
        assert_eq!(pick_pad(&board, at, Side::Bottom), Ok(None));
        let Ok(Some((uuid, pad, reference))) = pick_pad(&board, at, Side::Top) else {
            panic!("R2.1 is on the front");
        };
        assert_eq!((pad.as_str(), reference.as_str()), ("1", "R2"));

        let r2 = board.placement(&uuid).expect("R2");
        let mut files = BTreeMap::from([(
            file.clone(),
            lince_ecad::kicad::sexpr::Source::parse(&file, board.bytes()).expect("source"),
        )]);
        let staged = kicad_edit::apply(
            &mut files,
            &[kicad_edit::Edit {
                file: file.clone(),
                target: Target::Placement { uuid: uuid.clone() },
                change: Change::flip(r2.at, r2.rotation_mdeg, Placed::Back),
            }],
        )
        .expect("flipped");
        let flipped = BoardFile::parse(&file, &staged.bytes[&file]).expect("parsed");
        assert!(board_text(&file, &flipped).contains("R2 back at (18.6, 11.27) mm"));
        assert_eq!(pick_pad(&flipped, at, Side::Top), Ok(None));
        let Ok(Some((_, pad, reference))) = pick_pad(&flipped, at, Side::Bottom) else {
            panic!("R2.1 is on the back now");
        };
        assert_eq!((pad.as_str(), reference.as_str()), ("1", "R2"));
        let picked = PadRef {
            footprint: uuid,
            pad: "1".to_owned(),
        };
        assert!(!draw(&flipped, std::slice::from_ref(&picked)).is_empty());

        // The selected terminal follows either selection onto the flipped part's back: R2's
        // sheet pin 1 and R2's pad 1 both name pad 1 of the R2 placement.
        let sheet_files = super::super::circuit::kicad_files(&session);
        let r2_pin = lince_ecad::kicad::circuit::ProjectSheet::read(&sheet_files)
            .and_then(|sheet| sheet.parts())
            .expect("the divider sheet reads")
            .into_iter()
            .find(|p| p.reference == "R2")
            .and_then(|p| p.pins.get("1").cloned())
            .expect("R2 pin 1");
        let expected = Some((
            vec![picked.clone()],
            "R2 ~ passive: pin 1 → pad 1 · on the back, flipped".to_owned(),
        ));
        let by_pin = ObjectKey::SheetPin {
            sheet_path: r2_pin.path.clone(),
            symbol: r2_pin.symbol.clone(),
            pin: "1".to_owned(),
        };
        assert_eq!(
            selected_terminal(&sheet_files, Some(&by_pin), &path, &flipped),
            Ok(expected.clone())
        );
        let by_pad = ObjectKey::BoardPad {
            board: path.clone(),
            footprint: picked.footprint.clone(),
            pad: "1".to_owned(),
        };
        assert_eq!(
            selected_terminal(&sheet_files, Some(&by_pad), &path, &flipped),
            Ok(expected)
        );
        // Move part: R2 to (30, 10) mm on the back it was flipped to; its pads keep their nets.
        let to = [mm_to_nm("30", "x").expect("x"), mm_to_nm("10", "y").expect("y")];
        let moved = move_part(&flipped, &file, "R2", to).expect("a move");
        let mut files = BTreeMap::from([(
            file.clone(),
            lince_ecad::kicad::sexpr::Source::parse(&file, flipped.bytes()).expect("source"),
        )]);
        assert_eq!(moved.len(), 1, "no track reaches R2 yet, so only the placement moves");
        let staged = kicad_edit::apply(&mut files, &moved).expect("moved");
        let after = BoardFile::parse(&file, &staged.bytes[&file]).expect("parsed");
        let r2_after = after.placement(&picked.footprint).expect("R2");
        let r2_before = flipped.placement(&picked.footprint).expect("R2");
        assert_eq!(r2_after.at, to);
        assert_eq!(r2_after.side, Placed::Back);
        assert_eq!(r2_after.nets, r2_before.nets);
        assert!(board_text(&file, &after).contains("R2 back at (30, 10) mm"));
        assert_eq!(
            move_part(&flipped, &file, "R2", [to[0] * 2, to[1]]).map(|_| ()),
            Err("(60, 10) mm is off the board outline (0, 0)–(40, 20) mm".to_owned())
        );
        assert_eq!(
            move_part(&flipped, &file, "R9", to).map(|_| ()),
            Err("the board has no part \"R9\"".to_owned())
        );

        // A pad of another board names nothing here.
        let elsewhere = ObjectKey::BoardPad {
            board: "electronics/other.kicad_pcb".to_owned(),
            footprint: picked.footprint.clone(),
            pad: "1".to_owned(),
        };
        assert_eq!(
            selected_terminal(&sheet_files, Some(&elsewhere), &path, &flipped),
            Ok(None)
        );
    }

    /// 11, "choose **Add board from sheet**. Select the stack, outline and footprints. Route a net
    /// across layers in the board view, inspect a cross-section and jump to a selected pad's sheet
    /// pin": a blank project takes the published divider's library, the sheet tools draw and name
    /// its three nets, and the Board editor's own calls add the board (behind the Custom dependency
    /// review), route SENSE from J1.2 on the back through a via to R1.2 on the front as one edit,
    /// state both layers in the cross-section, pick J1.2 from the back and follow it to its sheet
    /// pin. Undo takes the route back whole.
    #[test]
    fn a_board_from_the_sheet_is_routed_across_layers_and_jumps_to_its_pin() {
        let mut session = drawn_divider();

        // Add board from sheet: two layers, 40 mm by 20 mm, the footprints the symbols name,
        // proposed by the project's writer and accepted as the Board proposal.
        let (path, name) = add_and_accept(&mut session, ["2", "40", "20", ""]);
        let read = |session: &Session| {
            BoardFile::parse(&name, session.bytes_of(&path).expect("the board")).expect("it reads")
        };
        let board = read(&session);
        assert_eq!(board.copper_layers(), ["F.Cu", "B.Cu"]);
        assert_eq!(board.placements().len(), 3);
        let again = add_board(&session, &["2", "40", "20", ""].map(str::to_owned))
            .expect_err("a board is added once");
        assert!(again.contains("already carries a board"), "{again}");
        // Each placement with its whole library footprint and its pads' sheet nets, read from the
        // applied board: the row is J1, R1, R2 across the middle of the 40 × 20 mm outline.
        assert_eq!(
            placed_text(&board),
            "J1 Ailuros:J1_Test at (5.9, 7.46) mm: 1 VIN, 2 SENSE, 3 RET; R1 Ailuros:R_Test at \
             (12.4, 11.27) mm: 1 VIN, 2 SENSE; R2 Ailuros:R_Test at (18.6, 11.27) mm: 1 SENSE, 2 \
             RET"
        );
        let text = board_text(&name, &board);
        assert!(text.contains("SENSE open in 3 pieces"), "{text}");

        // Route SENSE from J1.2 on the back, through a via, to R1.2 on the front.
        let pad_at = |board: &BoardFile, reference: &str, number: &str| {
            let placement = board
                .placements()
                .iter()
                .find(|p| p.reference() == Some(reference))
                .expect("placed");
            placement.pad_at(placement.footprint.pad(number).expect("a pad"))
        };
        let (j1_2, r1_2) = (pad_at(&board, "J1", "2"), pad_at(&board, "R1", "2"));
        let request = RouteRequest {
            net: "SENSE".to_owned(),
            from: "J1.2".to_owned(),
            to: "R1.2".to_owned(),
            layers: ("B.Cu".to_owned(), "F.Cu".to_owned()),
            via: Some([(j1_2[0] + r1_2[0]) / 2, j1_2[1]]),
            width: 250_000,
        };
        let route = route_net(&board, &name, &request, &mut Identities::seeded("route")).unwrap();
        apply(&mut session, Edit::Batch(route.into_iter().map(Edit::Sheet).collect()));
        let routed = read(&session);
        let text = board_text(&name, &routed);
        assert!(text.contains("SENSE open in 2 pieces"), "J1.2 and R1.2 are joined: {text}");
        let section = section_text(&routed);
        assert!(section.contains("F.Cu 0.035 mm: SENSE 1 track(s)"), "{section}");
        assert!(section.contains("B.Cu 0.035 mm: SENSE 1 track(s)"), "{section}");
        assert!(section.contains("SENSE via at "), "{section}");
        assert!(
            section.contains("F.Cu–B.Cu") || section.contains("B.Cu–F.Cu"),
            "the via joins the two faces: {section}"
        );

        // Pick J1.2 from the back and jump to its sheet pin.
        let Ok(Some((uuid, pad, reference))) = pick_pad(&routed, j1_2, Side::Bottom) else {
            panic!("J1.2 is a through-hole land, so the back reaches it");
        };
        assert_eq!((reference.as_str(), pad.as_str()), ("J1", "2"));
        let (pin, label) =
            sheet_pin_of(&session, &routed, &PadRef { footprint: uuid, pad }).unwrap();
        assert_eq!(label, "J1.2");
        let sheet = super::super::circuit::sheet(&session).unwrap();
        assert_eq!(sheet.terminal("J1.2").unwrap(), &pin);

        // Undo takes the whole route back.
        session.undo().unwrap();
        assert!(section_text(&read(&session)).contains("F.Cu 0.035 mm: no tracks"));
        assert!(read(&session).vias().is_empty());
    }

    /// The saved card's board, in the project and in the KiCad project.
    const CARD_BOARD: &str = "electronics/divider.kicad_pcb";
    const CARD_NAME: &str = "divider.kicad_pcb";

    /// The copper of the card's routed divider, as `Copper check` states it: the three groups of
    /// Divider.lingua's net table, from copper contact alone.
    const ROUTED: &str = "agrees with the sheet · the copper forms 3 group(s): J1.1, R1.1 · \
                          J1.2, R1.2, R2.1 · J1.3, R2.2";

    /// The saved card (`examples/Divider.ailuros`) as a session: its sheet, its bench map, J1.2's
    /// binding and its routed board.
    fn card() -> Session {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).expect("opens");
        Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0
    }

    fn board_in(session: &Session) -> BoardFile {
        BoardFile::parse(CARD_NAME, session.bytes_of(CARD_BOARD).expect("a board"))
            .expect("the codec reads it")
    }

    #[test]
    fn board_identity_uses_the_root_and_keeps_same_named_nets_separate() {
        use std::collections::BTreeSet;
        let s = card();
        let sheet = super::super::circuit::sheet(&s).unwrap();
        let board = board_in(&s);
        let pin = sheet.terminal("J1.2").unwrap().clone();
        let pad = sheet.pins_on(&board).unwrap().pad(&pin).unwrap().clone();
        let path = board.placement(&pad.footprint).unwrap().path.as_ref().unwrap();
        let root = sheet.at("/").unwrap().uuid();
        let alternate = if path.starts_with(&format!("/{root}/")) {
            sheet.instance_path(path).to_owned()
        } else {
            format!("/{root}{path}")
        };
        let text = std::str::from_utf8(board.bytes()).unwrap().replace(path.as_str(), &alternate);
        let changed = BoardFile::parse(CARD_NAME, text.as_bytes()).unwrap();
        assert_eq!(changed.placement(&pad.footprint).unwrap().path.as_ref(), Some(&alternate));
        let mapped = sheet.pins_on(&changed).unwrap();
        assert_eq!(mapped.pin(&pad), Some(&pin));
        assert_eq!(mapped.pad(&pin), Some(&pad));
        assert_eq!(copper_text(&sheet, &changed), copper_text(&sheet, &board));

        let mut graph = sheet.graph().clone();
        let original = graph.group_of(&pin).unwrap();
        graph.groups[original].remove(&pin);
        let split = graph.groups.len();
        graph.groups.push(BTreeSet::from([pin]));
        for (i, instance) in [(original, "a"), (split, "b")] {
            graph.names.insert(i, "FB".into());
            graph.net_names.insert(i, BTreeSet::from([format!("/{instance}/FB")]));
        }
        let findings = board.compare_checked(&graph).unwrap();
        assert!(findings.iter().any(|d| d.kind == DiscrepancyKind::Short
            && d.nets == ["/a/FB", "/b/FB"]));
    }

    fn copper_of(session: &Session) -> String {
        let sheet = super::super::circuit::sheet(session).expect("the sheet reads");
        copper_text(&sheet, &board_in(session))
    }

    fn bindings_of(session: &Session) -> String {
        let bindings = lince_ailuros_project::bindings::for_sheet(session.sources())
            .expect("the bindings read");
        bindings_text(session, &bindings, CARD_NAME, &board_in(session))
    }

    /// 11, "Test `board_from_sheet` by routing the divider from the saved bench file": the card
    /// without its board is the sheet and the bench map. The board editor adds the board, moves
    /// and flips the parts to the Record's placements (J1 on the front at (10, 5) mm, R1 and R2 on
    /// the back at (21, 5) and (30, 7.54) mm) and routes the three nets as the Record does, SENSE
    /// through a via at (16, 7.54) mm. The copper then forms the same groups the published card's
    /// copper forms, read by the same check from the card itself.
    #[test]
    fn the_saved_divider_is_routed_in_the_board_editor_into_the_cards_groups() {
        assert_eq!(copper_of(&card()), ROUTED, "the published card's own copper");

        let mut session = card();
        session
            .unstage_source(CARD_BOARD)
            .expect("the card carries its board");
        let contacts = session
            .bytes_of("bench/contacts.csv")
            .expect("the bench map")
            .to_vec();
        let (path, file) = add_and_accept(&mut session, ["2", "40", "25", ""]);
        assert_eq!((path.as_str(), file.as_str()), (CARD_BOARD, CARD_NAME));
        // Nets are names on pads, not copper: every terminal is its own piece until routed.
        let unrouted = copper_of(&session);
        assert!(unrouted.starts_with("6 difference(s) from the sheet · "), "{unrouted}");
        let sense = "open: sheet net SENSE lands on 3 pieces of copper: J1.2 | R1.2 | R2.1";
        assert!(unrouted.contains(sense), "{unrouted}");

        for (reference, to) in [
            ("J1", [10_000_000, 5_000_000]),
            ("R1", [21_000_000, 5_000_000]),
            ("R2", [30_000_000, 7_540_000]),
        ] {
            let edits = move_part(&board_in(&session), &file, reference, to)
                .unwrap_or_else(|e| panic!("{e}"));
            apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        }
        for reference in ["R1", "R2"] {
            let (onto, edit) =
                flip_part(&board_in(&session), &file, reference).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(onto, Placed::Back);
            apply(&mut session, Edit::Sheet(edit));
        }
        let mut ids = Identities::seeded("route-the-card");
        for (net, from, to, layers, via) in [
            ("VIN", "J1.1", "R1.1", ("B.Cu", "B.Cu"), None),
            ("RET", "J1.3", "R2.2", ("B.Cu", "B.Cu"), None),
            ("SENSE", "J1.2", "R1.2", ("F.Cu", "B.Cu"), Some([16_000_000, 7_540_000])),
            ("SENSE", "R1.2", "R2.1", ("B.Cu", "B.Cu"), None),
        ] {
            let request = RouteRequest {
                net: net.to_owned(),
                from: from.to_owned(),
                to: to.to_owned(),
                layers: (layers.0.to_owned(), layers.1.to_owned()),
                via,
                width: 250_000,
            };
            let edits = route_net(&board_in(&session), &file, &request, &mut ids)
                .unwrap_or_else(|e| panic!("{net} {from}–{to}: {e}"));
            apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        }
        assert_eq!(copper_of(&session), ROUTED, "the editor's copper forms the card's groups");
        assert!(
            board_text(&file, &board_in(&session)).contains(
                "J1 front at (10, 5) mm, R1 back at (21, 5) mm, R2 back at (30, 7.54) mm"
            )
        );

        // The bench map stays the earlier implementation, byte for byte.
        assert_eq!(session.bytes_of("bench/contacts.csv"), Some(contacts.as_slice()));
        // Adding the board remaps the binding by its stable sheet terminal.
        // The stored placement must now be the new J1, even after routing.
        let board = board_in(&session);
        let sheet = super::super::circuit::sheet(&session).unwrap();
        let pin = sheet.terminal("J1.2").unwrap();
        let links = sheet.pins_on(&board).unwrap();
        let pad = links.pad(pin).expect("J1.2 lands on a pad");
        assert_ne!(pad.footprint, "9a510d2b-744a-40a6-aaeb-000000000100");
        let stored = std::str::from_utf8(session.bytes_of("assembly/bindings.json").unwrap()).unwrap();
        assert!(stored.contains(&pad.footprint), "{stored}");
        assert_eq!(bindings_of(&session), "head-test.sense → J1.2 on the front · stored pad agrees");
    }

    /// 11, "Delete the SENSE via and inspect the isolated contact. Restore it, bridge SENSE to RET
    /// and require a short. Reopen after repair. Verify the original bench map, bottom-side
    /// placement and J1.2 binding independently", on the saved card, with Divider.lingua's two
    /// changes: remove the via at (16, 7.54) mm, then connect (21, 7.54) to (21, 10.08) mm with a
    /// SENSE track on B.Cu. Every track keeps the net name it was written with, so each fault is
    /// found from copper contact and terminal identity alone.
    #[test]
    fn a_removed_via_and_a_bridge_are_found_from_copper_and_the_repair_reopens() {
        let mut session = card();
        let routed = session.bytes_of(CARD_BOARD).expect("the board").to_vec();
        let contacts = session
            .bytes_of("bench/contacts.csv")
            .expect("the bench map")
            .to_vec();
        assert_eq!(copper_of(&session), ROUTED);

        // Delete the SENSE via: J1.2 is left alone on its piece of copper.
        let (edit, which) = remove_via(&board_in(&session), CARD_NAME, [16_000_000, 7_540_000])
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(which, "the SENSE via at (16, 7.54) mm");
        apply(&mut session, Edit::Sheet(edit));
        let open = board_in(&session);
        assert_eq!(
            copper_of(&session),
            "1 difference(s) from the sheet · open: sheet net SENSE lands on 2 pieces of copper: \
             J1.2 | R1.2, R2.1"
        );
        assert!(
            open.segments().iter().filter(|s| s.net.as_deref() == Some("SENSE")).count() == 3,
            "the SENSE tracks are all still there and still named SENSE"
        );
        // The isolated contact, inspected: picked on the front where J1.2 is, it is J1's pad 2.
        let (_, pad, reference) = pick_pad(&open, [10_000_000, 7_540_000], Side::Top)
            .expect("the copper reads")
            .expect("a pad is there");
        assert_eq!((reference.as_str(), pad.as_str()), ("J1", "2"));
        assert_eq!(
            remove_via(&open, CARD_NAME, [16_000_000, 7_540_000]).map(|(_, which)| which),
            Err("no via at (16, 7.54) mm".to_owned())
        );

        // Restore it: the board is the card's again.
        session.undo().expect("the via is restored");
        assert_eq!(session.bytes_of(CARD_BOARD), Some(routed.as_slice()));
        assert_eq!(copper_of(&session), ROUTED);

        // Bridge SENSE to RET with a track named SENSE: a short, though no name changed.
        let bridge = add_track(
            &board_in(&session),
            CARD_NAME,
            [[21_000_000, 7_540_000], [21_000_000, 10_080_000]],
            "B.Cu",
            "SENSE",
            250_000,
            &mut Identities::seeded("bridge"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Sheet(bridge));
        assert_eq!(
            copper_of(&session),
            "1 difference(s) from the sheet · short: J1.2, J1.3, R1.2, R2.1, R2.2 share one piece \
             of copper across sheet nets RET, SENSE"
        );
        assert!(
            add_track(
                &board_in(&session),
                CARD_NAME,
                [[21_000_000, 7_540_000], [21_000_000, 7_540_000]],
                "B.Cu",
                "SENSE",
                250_000,
                &mut Identities::seeded("again"),
            )
            .is_err(),
            "a track of one point is refused"
        );
        assert!(
            add_track(
                &board_in(&session),
                CARD_NAME,
                [[21_000_000, 7_540_000], [21_000_000, 10_080_000]],
                "In1.Cu",
                "SENSE",
                250_000,
                &mut Identities::seeded("again"),
            )
            .is_err_and(|e| e.starts_with("In1.Cu is not a copper layer of this board")),
            "a layer the stack does not have is refused"
        );

        // Repair, save and reopen.
        session.undo().expect("the bridge is removed");
        assert_eq!(session.bytes_of(CARD_BOARD), Some(routed.as_slice()));
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let destination = scratch.path().join("Divider.ailuros");
        session
            .save_revision(
                &destination,
                lince_ailuros_package::write::Expectation::absent(),
            )
            .expect("the save runs")
            .receipt()
            .expect("a receipt");
        let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
        let reopened = Session::open(&mut archive, Limits::DEFAULT)
            .expect("it reopens")
            .0;
        assert_eq!(reopened.bytes_of(CARD_BOARD), Some(routed.as_slice()));
        assert_eq!(copper_of(&reopened), ROUTED);

        // Each, independently. The original bench map: its bytes, and the sockets of the SENSE
        // leads read from it alone.
        assert_eq!(reopened.bytes_of("bench/contacts.csv"), Some(contacts.as_slice()));
        let map = lince_ailuros_project::bench::Contacts::read(
            reopened.bytes_of("bench/contacts.csv").expect("the bench map"),
        )
        .expect("it reads");
        let socket = |label: &str| {
            map.rows()
                .iter()
                .find(|row| row.label() == label)
                .map(|row| row.socket.clone())
        };
        assert_eq!(
            ["J1.2", "R1.2", "R2.1"].map(socket),
            [Some("A2".to_owned()), Some("B6".to_owned()), Some("D2".to_owned())]
        );
        // The bottom-side placement: both resistors flipped onto the back, J1 on the front.
        let board = board_in(&reopened);
        let faces: Vec<(String, Placed, bool)> = board
            .placements()
            .iter()
            .map(|p| (p.reference().unwrap_or("?").to_owned(), p.side, p.mirror))
            .collect();
        assert_eq!(
            faces,
            [
                ("J1".to_owned(), Placed::Front, false),
                ("R1".to_owned(), Placed::Back, true),
                ("R2".to_owned(), Placed::Back, true),
            ]
        );
        // J1.2's binding: found from its sheet terminal, on J1's pad 2, the pad it stored.
        assert_eq!(
            bindings_of(&reopened),
            "head-test.sense → J1.2 on the front · stored pad agrees"
        );
    }

    /// 11, "Refactor Board routing, Board rules and Board fabrication to use one selected project
    /// revision ... Draw outlines, cutouts and mounting holes", on the saved card. The rule check
    /// and the delivery read the routed board exactly and carry the stamp of the one revision they
    /// were read from. A 3.2 mm mounting hole at (36, 21) mm, a cutout at (24, 15)–(28, 19) mm
    /// and a five-sided outline are drawn on it, each one guarded edit, and the copper stays the
    /// card's three groups throughout. The native shop reader must recover the exact drills
    /// and profile and reject a change to the plating. A cutout over a pad and an outline that leaves a
    /// part off the board are refused by name.
    #[test]
    fn the_cards_board_is_holed_cut_and_reshaped_and_checked_on_one_revision() {
        let mut session = card();
        let stamp = revision_of(&session, CARD_BOARD);
        let digest = &session.sources()[CARD_BOARD].digest[..12];
        assert!(stamp.contains(&format!("{CARD_BOARD} {digest}")), "{stamp}");
        assert!(stamp.contains(", draft "), "{stamp}");
        let routed = board_in(&session);
        let mut reports = PanelReports::default();
        let rules = rules_text(&routed);
        assert_eq!(reports.read(&session, CARD_BOARD, &routed)[0], rules);
        assert!(!rules.starts_with("not checked"), "{rules}");
        assert!(rules.contains("clearance 0.2 mm, width 0.2 mm, drill 0.25 mm"), "{rules}");
        let delivered = fabrication_text(&routed);
        assert!(delivered.contains("read back: 3 package(s), "), "{delivered}");
        assert!(delivered.contains(", 7 terminal(s), 3 net(s), "), "{delivered}");

        // A mounting hole: an unplated pad the copper does not see.
        let (edit, reference) = add_mounting_hole(
            &routed,
            CARD_NAME,
            [36_000_000, 21_000_000],
            3_200_000,
            &mut Identities::seeded("hole"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(reference, "H1");
        apply(&mut session, Edit::Sheet(edit));
        assert_ne!(revision_of(&session, CARD_BOARD), stamp, "a new draft of the board");
        assert_eq!(copper_of(&session), ROUTED, "a hole joins and parts no copper");
        let holed = board_in(&session);
        let hole = holed.placements().iter().find(|p| p.reference() == Some("H1")).unwrap();
        let source = holed.source();
        let properties = source.children_named(hole.node, "property");
        assert_eq!(properties.len(), 2);
        for index in properties {
            let property = source.node(index).unwrap();
            assert_eq!(property.child("hide").unwrap().text(1), Some("yes"));
            let font = property.child("effects").unwrap().child("font").unwrap();
            assert_eq!(font.child("size").unwrap().text(1), Some("1"));
            assert_eq!(font.child("size").unwrap().text(2), Some("1"));
            assert_eq!(font.child("thickness").unwrap().text(1), Some("0.15"));
        }
        let drawn = frame::frame(&holed).unwrap_or_else(|e| panic!("{e}"));
        assert!(drawn.holes.iter().any(|h| !h.plated && h.at == [36_000_000, 21_000_000]));
        let check = |board: &BoardFile, corners: usize, cutouts: usize| {
            let shape = format!("{corners} outline vertices, {cutouts} cutout(s), 1 unplated drill(s)");
            let rules = rules_text(board);
            assert!(rules.contains("clearance 0.2 mm") && rules.contains(&shape), "{rules}");
            assert!(!rules.contains("physical findings"), "{rules}");
            let delivered = fabrication_text(board);
            assert!(delivered.starts_with(&format!("IPC-2581C read back · {shape}")), "{delivered}");
            // Three connector drills, one via, one unplated mounting hole. Its
            // centre is in board coordinates, after the A-to-B frame change.
            assert!(delivered.contains("5 drill(s) · 3 copper group(s) · unplated hole width 3.2 mm at (36, 21) mm"), "{delivered}");
            assert!(delivered.contains("separate files unavailable"), "{delivered}");
            assert!(!delivered.contains("release blocked"), "{delivered}");
        };
        check(&holed, 4, 0);
        let current = reports.read(&session, CARD_BOARD, &holed);
        assert_eq!(current[0], rules_text(&holed));
        assert_eq!(current[1], fabrication_text(&holed));
        let process = process::preset(DEFAULT_PROCESS).unwrap();
        let physical = lince_ecad::kicad::finished::Finished::read(&holed, [0, 0]).unwrap();
        let omitted = omitted_parts(&holed);
        let job = fabrication::shop::prepare(&physical, &process, &Constraints::default(), &omitted).unwrap();
        let altered = job.xml.replacen("platingStatus=\"NONPLATED\"", "platingStatus=\"PLATED\"", 1);
        assert_ne!(altered, job.xml);
        assert!(fabrication_review::shop::received(&altered, &physical, &process, &omitted).is_err());

        let mut narrow = Chosen { process, from: None };
        narrow.process.max_drill = 3_000_000;
        let limits = Constraints::default();
        let rules = rules_report(&holed, &narrow, &limits);
        assert!(rules.contains("cannot cut this hole of 3200000 nm"), "{rules}");
        assert!(!rules.starts_with("passes"), "{rules}");
        let refused = fabrication_report(&holed, &narrow.process, &limits);
        assert!(refused.contains("release blocked") && refused.contains("cannot cut this hole"), "{refused}");
        let near = add_mounting_hole(
            &holed,
            CARD_NAME,
            [10_000_000, 6_000_000],
            3_200_000,
            &mut Identities::seeded("near"),
        )
        .map(|_| ());
        assert_eq!(near, Err("it would cut into J1.1".to_owned()));

        // A cutout: refused over a pad, drawn clear of the copper, then removed.
        let over = add_cutout(
            &holed,
            CARD_NAME,
            typed_shape("8,3; 12,7").expect("a shape"),
            &mut Identities::seeded("over"),
        )
        .map(|_| ());
        assert_eq!(over, Err("J1.1 at (10, 5) mm would be cut away".to_owned()));
        let edit = add_cutout(
            &holed,
            CARD_NAME,
            typed_shape("24,15; 28,19").expect("a shape"),
            &mut Identities::seeded("cut"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Sheet(edit));
        assert_eq!(copper_of(&session), ROUTED, "a cutout clear of the copper changes none");
        let cut = board_in(&session);
        assert_eq!(frame::outline(&cut).expect("a frame").1.len(), 1);
        check(&cut, 4, 1);
        let moved = pose_part(&cut, CARD_NAME, "R2", [26_000_000, 17_000_000], 0).map(|_| ());
        assert!(
            moved.is_err_and(|e| e.starts_with("(26, 17) mm is in the cutout drawn by gr_rect ")),
            "a part is not placed in a cutout"
        );
        let edits = remove_cutout(&cut, CARD_NAME, [26_000_000, 17_000_000])
            .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        assert!(frame::outline(&board_in(&session)).expect("a frame").1.is_empty());

        // The outline: refused when it leaves J1 off the board, then redrawn with a cut corner.
        let off = draw_outline(
            &board_in(&session),
            CARD_NAME,
            typed_shape("15,0; 40,0; 40,25; 15,25").expect("a shape"),
            &mut Identities::seeded("off"),
        )
        .map(|_| ());
        assert_eq!(
            off,
            Err("J1.1 at (10, 5) mm would fall outside the new outline".to_owned())
        );
        let edits = draw_outline(
            &board_in(&session),
            CARD_NAME,
            typed_shape("0,0; 40,0; 40,20; 35,25; 0,25").expect("a shape"),
            &mut Identities::seeded("outline"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(edits.len(), 2, "the rectangle removed and the polygon drawn");
        apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        let reshaped = board_in(&session);
        let (outline, _) = frame::outline(&reshaped).expect("a frame");
        assert_eq!(outline.points.len(), 5);
        assert_eq!(copper_of(&session), ROUTED);
        check(&reshaped, 5, 0);
        assert_ne!(draw(&reshaped, &[]), draw(&routed, &[]), "the drawing shows the new shape");
    }

    /// 11, "Place parts at arbitrary angles on either face": R2, on the back of the card, is turned
    /// to 30° where it stands. Its pads turn with it and the two tracks that start on them follow,
    /// so the copper is still the card's three groups, and the rule check reads the turned part. An
    /// anchor off the outline is refused.
    #[test]
    fn a_part_on_the_back_turns_to_thirty_degrees_with_its_tracks() {
        let mut session = card();
        let board = board_in(&session);
        let edits = pose_part(&board, CARD_NAME, "R2", [30_000_000, 7_540_000], 30_000)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(edits.len(), 3, "the placement and the RET and SENSE track ends on its pads");
        apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        let turned = board_in(&session);
        let r2 = turned
            .placements()
            .iter()
            .find(|p| p.reference() == Some("R2"))
            .expect("R2");
        assert_eq!((r2.rotation_mdeg, r2.side), (30_000, Placed::Back));
        assert!(r2.footprint.pads.iter().all(|p| p.rotation_mdeg == 30_000));
        let two = r2.pad_at(r2.footprint.pad("2").expect("pad 2"));
        assert_eq!(two, [31_270_000, 9_739_705], "(0, 2.54) mm turned 30°");
        assert!(
            turned
                .segments()
                .iter()
                .any(|s| s.net.as_deref() == Some("RET") && s.end == two),
            "the RET track follows R2.2"
        );
        assert_eq!(copper_of(&session), ROUTED);
        let rules = rules_text(&turned);
        assert!(!rules.starts_with("not checked"), "{rules}");
        assert_eq!(
            pose_part(&turned, CARD_NAME, "R2", [45_000_000, 5_000_000], 30_000).map(|_| ()),
            Err("(45, 5) mm is off the board outline (0, 0)–(40, 25) mm".to_owned())
        );
    }

    /// 11, "Preview additions, removals and changed nets when the schematic changes. Match by
    /// identity across renames ... Reject an outdated proposal with its conflicting edits
    /// visible", on the saved card. R2 renamed R3 on the sheet is previewed as one rename of the
    /// same placement. Once R2 is moved on the board the proposal is outdated, and the move is
    /// named; previewed again and accepted, the board carries R3 where R2 was moved, with its
    /// tracks, and its copper still forms the card's three groups.
    #[test]
    fn a_sheet_rename_is_previewed_refused_when_outdated_and_accepted() {
        let mut session = card();
        let agrees = propose_update(&session).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            update_text(&agrees),
            "the board agrees with the sheet · keeps 3 placement(s), 5 track(s), 1 via(s)"
        );
        apply(
            &mut session,
            Edit::Sheet(kicad_edit::Edit {
                file: "divider.kicad_sch".to_owned(),
                target: Target::Symbol {
                    uuid: "9a510d2b-744a-40a6-aaeb-000000000004".to_owned(),
                },
                change: Change::RenameReference {
                    reference: "R3".to_owned(),
                },
            }),
        );
        let held = propose_update(&session).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            update_text(&held),
            "1 change(s): rename R2 to R3 · keeps 2 placement(s), 5 track(s), 1 via(s)"
        );
        assert_eq!(outdated(&held, &session), None);
        assert!(outdated(&agrees, &session).is_some(), "the sheet changed since");

        let edits = move_part(&board_in(&session), CARD_NAME, "R2", [31_000_000, 7_540_000])
            .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        assert_eq!(
            outdated(&held, &session),
            Some(vec![
                "R2 was moved since the proposal, from (30, 7.54) mm at 0° to (31, 7.54) mm at 0°"
                    .to_owned()
            ])
        );

        let fresh = propose_update(&session).unwrap_or_else(|e| panic!("{e}"));
        apply(
            &mut session,
            Edit::Batch(fresh.proposal.edits.into_iter().map(Edit::Sheet).collect()),
        );
        let board = board_in(&session);
        let r3 = board
            .placements()
            .iter()
            .find(|p| p.reference() == Some("R3"))
            .expect("R3 on the board");
        assert_eq!(r3.at, [31_000_000, 7_540_000], "where R2 was moved");
        assert_eq!(
            copper_of(&session),
            "agrees with the sheet · the copper forms 3 group(s): J1.1, R1.1 · J1.2, R1.2, R3.1 \
             · J1.3, R3.2"
        );
        assert!(update_text(&propose_update(&session).expect("a proposal")).starts_with(
            "the board agrees with the sheet"
        ));
    }

    /// 11, "Offer deliberate back-annotation for edits such as swapping equivalent pins": R1's
    /// two pad nets exchanged on the card's board are offered as a swap, and carrying it back
    /// turns R1 on the sheet, after which the board and the sheet agree.
    #[test]
    fn a_swap_on_the_board_is_carried_back_to_the_sheet() {
        let mut session = card();
        let net = |pad: &str, net: &str| {
            Edit::Sheet(kicad_edit::Edit {
                file: CARD_NAME.to_owned(),
                target: Target::Pad {
                    footprint: "9a510d2b-744a-40a6-aaeb-000000000101".to_owned(),
                    pad: pad.to_owned(),
                },
                change: Change::SetPadNet {
                    net: net.to_owned(),
                },
            })
        };
        apply(&mut session, Edit::Batch(vec![net("1", "SENSE"), net("2", "VIN")]));
        let held = propose_update(&session).unwrap_or_else(|e| panic!("{e}"));
        let text = update_text(&held);
        assert!(
            text.contains(
                "R1.1 and R1.2 are swapped on the board: Back-annotate swaps keeps it on the \
                 sheet instead"
            ),
            "{text}"
        );
        let edits = back_annotation(&session, &held).unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
        let after = update_text(&propose_update(&session).unwrap_or_else(|e| panic!("{e}")));
        assert!(after.starts_with("the board agrees with the sheet"), "{after}");
    }

    /// The edits a board operation made, applied as one guarded edit.
    fn apply_all(session: &mut Session, edits: Vec<kicad_edit::Edit>) {
        apply(session, Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()));
    }

    fn remaining_of(session: &Session) -> String {
        tracks::remaining_text(&board_in(session))
    }

    fn uuid_of_part(board: &BoardFile, reference: &str) -> String {
        board
            .placements()
            .iter()
            .find(|p| p.reference() == Some(reference))
            .expect("the card places it")
            .uuid
            .clone()
    }

    fn typed(scope: &str) -> TrackTyped {
        TrackTyped {
            scope: scope.to_owned(),
            grid: SNAP_GRID.to_owned(),
            ..TrackTyped::default()
        }
    }

    /// 11, "Route by selecting a net or pad … Show remaining connections from actual copper contact
    /// after every edit", on the saved card. With the SENSE via removed, copper contact leaves J1.2
    /// on its own piece; by hand from Divider.lingua's coordinates the nearest pad of SENSE beyond
    /// it is R1.2, 11 mm along y = 7.54 mm (R2.1 is 20 mm away), and B.Cu is the one layer both
    /// reach (R1 is a surface part on the back). Picking J1.2 and routing the selection lays that
    /// one track and the copper forms the card's three groups again. Removing the whole VIN route
    /// and routing the net VIN by name does the same for J1.1 – R1.1, and Undo takes it back.
    #[test]
    fn a_selected_pad_or_net_is_routed_from_what_copper_contact_leaves() {
        let mut session = card();
        assert_eq!(remaining_of(&session), "none: every net is joined in copper");
        let (edit, _) = remove_via(&board_in(&session), CARD_NAME, [16_000_000, 7_540_000])
            .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Sheet(edit));
        assert_eq!(remaining_of(&session), "1 left · SENSE J1.2 – R1.2 11 mm");

        let board = board_in(&session);
        let selected = ObjectKey::BoardPad {
            board: CARD_BOARD.to_owned(),
            footprint: uuid_of_part(&board, "J1"),
            pad: "2".to_owned(),
        };
        let mut ids = Identities::seeded("route-selection");
        let (edits, said) = route_selection(
            &board,
            CARD_NAME,
            CARD_BOARD,
            Some(&selected),
            "",
            250_000,
            &mut ids,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(said, "Route SENSE from J1.2 to R1.2: 1 track(s) on B.Cu");
        apply_all(&mut session, edits);
        assert_eq!(remaining_of(&session), "none: every net is joined in copper");
        assert_eq!(copper_of(&session), ROUTED);
        assert!(board_in(&session).segments().iter().any(|s| {
            s.layer == "B.Cu"
                && s.net.as_deref() == Some("SENSE")
                && [s.start, s.end] == [[10_000_000, 7_540_000], [21_000_000, 7_540_000]]
        }));

        // A whole route removed, then the net routed by its name.
        let board = board_in(&session);
        let (vin, _) = pick_track(&board, [15_000_000, 5_000_000], "B.Cu")
            .unwrap_or_else(|e| panic!("{e}"));
        let (edits, said) = track_op(TrackOp::Remove, &board, CARD_NAME, &vin, &typed("route"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(said, "Remove 1 item(s): the VIN track from (10, 5) mm to (21, 5) mm on B.Cu");
        apply_all(&mut session, edits);
        assert_eq!(remaining_of(&session), "1 left · VIN J1.1 – R1.1 11 mm");
        let board = board_in(&session);
        // The editor still holds the identity just picked for Remove.
        let removed = ObjectKey::Copper { board: CARD_BOARD.to_owned(), uuid: vin };
        let refused = route_selection(&board, CARD_NAME, CARD_BOARD, Some(&removed), " ", 250_000, &mut ids)
            .expect_err("a removed track is no longer a route choice");
        assert!(refused.contains("pick another or name the Net"), "{refused}");
        let (edits, said) =
            route_selection(&board, CARD_NAME, CARD_BOARD, Some(&removed), "VIN", 250_000, &mut ids)
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(said, "Route VIN from J1.1 to R1.1: 1 track(s) on B.Cu");
        apply_all(&mut session, edits);
        assert_eq!(copper_of(&session), ROUTED);
        let refused = route_selection(&board_in(&session), CARD_NAME, CARD_BOARD, None, "VIN", 250_000, &mut ids)
            .expect_err("VIN is joined");
        assert_eq!(refused, "VIN is already joined in copper");
        session.undo().expect("the route undoes");
        assert_eq!(remaining_of(&session), "1 left · VIN J1.1 – R1.1 11 mm");
    }

    /// 11, "Snap, bend, drag, push aside, lock, remove and undo individual tracks or whole routes",
    /// on the saved card. A free VIN track laid on F.Cu 0.30 mm (centre to centre) above the SENSE
    /// track J1.2 – via comes within the 0.2 mm clearance: by hand the two 0.25 mm tracks need
    /// 0.125 + 0.125 + 0.2 = 0.45 mm, so SENSE is pushed 0.15 mm further down, its ends linked to
    /// J1.2 and the via so the card's groups stand. Locked, it refuses the push and its removal.
    /// A bend at (20, 12) mm splits RET in two through that point, dragging the via takes both
    /// SENSE tracks along, and dragging the RET route moves its corner while its pad ends stay.
    #[test]
    fn tracks_and_routes_are_snapped_locked_pushed_bent_dragged_and_undone() {
        let mut session = card();
        let mut ids = Identities::seeded("track-edits");
        let board = board_in(&session);
        let on_land = snapped(&board, [10_300_000, 7_700_000], "F.Cu", SNAP_GRID)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((on_land.at, on_land.by.as_str()), ([10_000_000, 7_540_000], "J1.2"));
        let free = snapped(&board, [13_011_000, 7_243_000], "F.Cu", SNAP_GRID)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((free.at, free.by.as_str()), ([13_020_000, 7_240_000], "the 0.02 mm grid"));

        let edit = add_track(
            &board,
            CARD_NAME,
            [[12_000_000, 7_240_000], [14_500_000, 7_240_000]],
            "F.Cu",
            "VIN",
            250_000,
            &mut ids,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, Edit::Sheet(edit));
        assert_eq!(copper_of(&session), ROUTED, "0.30 mm apart, the two tracks do not touch");

        let board = board_in(&session);
        let (sense, words) = pick_track(&board, [13_000_000, 7_540_000], "F.Cu")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(words, "the SENSE track from (10, 7.54) mm to (16, 7.54) mm on F.Cu");
        let (vin, _) = pick_track(&board, [13_000_000, 7_240_000], "F.Cu")
            .unwrap_or_else(|e| panic!("{e}"));
        let (edits, said) = track_op(TrackOp::Lock, &board, CARD_NAME, &sense, &typed("track"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(said, format!("Lock 1 item(s): {words}"));
        apply_all(&mut session, edits);
        let board = board_in(&session);
        assert!(board.segments().iter().any(|s| s.uuid == sense && s.locked));
        let refused = track_op(TrackOp::Push, &board, CARD_NAME, &vin, &typed("track"), &mut ids)
            .expect_err("a locked track is not pushed");
        assert!(refused.contains("which is locked stands in the way"), "{refused}");
        let refused = track_op(TrackOp::Remove, &board, CARD_NAME, &sense, &typed("track"), &mut ids)
            .expect_err("a locked track is not removed");
        assert!(refused.ends_with("is locked; unlock it first"), "{refused}");
        let (edits, _) = track_op(TrackOp::Unlock, &board, CARD_NAME, &sense, &typed("track"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);

        let board = board_in(&session);
        let (edits, said) = track_op(TrackOp::Push, &board, CARD_NAME, &vin, &typed("track"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(said.contains("pushed the SENSE track from (10, 7.54) mm to (16, 7.54) mm on F.Cu aside by 0.15"), "{said}");
        apply_all(&mut session, edits);
        let board = board_in(&session);
        let pushed = board.segments().iter().find(|s| s.uuid == sense).expect("kept its identity");
        let apart = pushed.start[1] - 7_240_000;
        assert!(apart > 450_000 && apart <= 451_000, "{apart} nm between centre lines");
        assert_eq!((pushed.start[0], pushed.end[0], pushed.end[1]), (10_000_000, 16_000_000, pushed.start[1]));
        assert_eq!(copper_of(&session), ROUTED, "linked to J1.2 and the via, SENSE stays joined");
        session.undo().expect("the push undoes");
        let board = board_in(&session);
        let back = board.segments().iter().find(|s| s.uuid == sense).expect("kept");
        assert_eq!([back.start, back.end], [[10_000_000, 7_540_000], [16_000_000, 7_540_000]]);
        let (edits, _) = track_op(TrackOp::Remove, &board, CARD_NAME, &vin, &typed("track"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);

        // Bend RET at (20, 12) mm: one track keeps its identity to the corner, one runs on.
        let board = board_in(&session);
        let (ret, _) = pick_track(&board, [20_000_000, 10_080_000], "B.Cu")
            .unwrap_or_else(|e| panic!("{e}"));
        let bend_to = TrackTyped {
            to: ["20".to_owned(), "12".to_owned()],
            ..typed("track")
        };
        let (edits, said) = track_op(TrackOp::Bend, &board, CARD_NAME, &ret, &bend_to, &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            said,
            "Bend the RET track from (10, 10.08) mm to (30, 10.08) mm on B.Cu at (20, 12) mm, \
             caught by the 0.02 mm grid"
        );
        apply_all(&mut session, edits);
        let ret_tracks = |session: &Session| {
            let mut ends: Vec<[Point; 2]> = board_in(session)
                .segments()
                .iter()
                .filter(|s| s.net.as_deref() == Some("RET"))
                .map(|s| [s.start, s.end])
                .collect();
            ends.sort();
            ends
        };
        assert_eq!(
            ret_tracks(&session),
            vec![
                [[10_000_000, 10_080_000], [20_000_000, 12_000_000]],
                [[20_000_000, 12_000_000], [30_000_000, 10_080_000]],
            ]
        );
        assert!(board_in(&session).segments().iter().any(|s| s.uuid == ret));
        assert_eq!(copper_of(&session), ROUTED);

        // Drag the via 0.5 mm down: both SENSE tracks that end on it follow.
        let board = board_in(&session);
        let (via, words) = pick_track(&board, [16_000_000, 7_540_000], "")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(words, "the SENSE via at (16, 7.54) mm");
        let drag_to = TrackTyped {
            grab: ["16".to_owned(), "7.54".to_owned()],
            to: ["16".to_owned(), "8.04".to_owned()],
            ..typed("track")
        };
        let (edits, _) = track_op(TrackOp::Drag, &board, CARD_NAME, &via, &drag_to, &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        let board = board_in(&session);
        assert_eq!(board.vias().iter().find(|v| v.uuid == via).map(|v| v.at), Some([16_000_000, 8_040_000]));
        let ends = |uuid: &str| board.segments().iter().find(|s| s.uuid == uuid).map(|s| [s.start, s.end]);
        assert_eq!(ends(&sense), Some([[10_000_000, 7_540_000], [16_000_000, 8_040_000]]));
        assert_eq!(
            ends("f6d207da-20a5-4e1d-a8bf-c285913c14c3"),
            Some([[16_000_000, 8_040_000], [21_000_000, 7_540_000]])
        );
        assert_eq!(copper_of(&session), ROUTED);

        // Drag the whole RET route 1 mm down from its corner: the ends on J1.3 and R2.2 stay.
        let route_to = TrackTyped {
            grab: ["20".to_owned(), "12".to_owned()],
            to: ["20".to_owned(), "13".to_owned()],
            ..typed("route")
        };
        let (edits, _) = track_op(TrackOp::Drag, &board, CARD_NAME, &ret, &route_to, &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        assert_eq!(
            ret_tracks(&session),
            vec![
                [[10_000_000, 10_080_000], [20_000_000, 13_000_000]],
                [[20_000_000, 13_000_000], [30_000_000, 10_080_000]],
            ]
        );
        assert_eq!(copper_of(&session), ROUTED);
        session.undo().expect("the route drag undoes");
        assert_eq!(ret_tracks(&session)[0][1], [20_000_000, 12_000_000]);
    }

    /// 11, "Support … copper pours, thermal reliefs and keepouts", on the saved card. A RET pour
    /// over the front keeps, by hand, 0.5 mm from J1.2's 0.9 mm land radius, 0.5 mm from the
    /// SENSE track's 0.125 mm half width and from J1.1's 1.8 mm square land, and 0.3 mm from the
    /// edge; it joins J1.3 through spokes across a 0.5 mm gap (copper at 0.25 mm out along x and
    /// along y, none at 45°) without touching another net, so the card's groups stand. A keepout
    /// forbidding pours empties its rectangle at once; one forbidding tracks refuses the RET
    /// route by name until it is removed.
    #[test]
    fn a_pour_keeps_clear_joins_its_pads_by_spokes_and_keepouts_hold() {
        let mut session = card();
        let mut ids = Identities::seeded("pours");
        let edits = add_pour(&board_in(&session), CARD_NAME, "RET", "F.Cu", "0,0; 40,25", &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        let board = board_in(&session);
        let said = pour::pours_text(&board, ROUTER.edge);
        // An imported edit may change a zone before the pour is recomputed.
        // Every physical consumer must flag that revision as stale.
        {
            use lince_ecad::kicad::finished::Finished;
            let mut changed = board.source().clone();
            let zone = changed.children_named(0, "zone")[0];
            let drop_fills = changed.children_named(zone, "filled_polygon").into_iter()
                .map(|node| lince_ecad::kicad::sexpr::Rewrite::Delete { node }).collect::<Vec<_>>();
            changed.rewrite(&drop_fills).unwrap();
            let stale = BoardFile::parse(CARD_NAME, changed.bytes()).unwrap();
            let Err(reason) = Finished::read(&stale, [0, 0]) else { panic!("accepted a stale pour") };
            assert!(reason.contains("RET") && reason.contains("needs refilling"));
            assert!(fabrication_text(&stale).contains("needs refilling"));
            assert!(Finished::read(&board, [0, 0]).is_ok());
        }
        assert!(said.starts_with("RET pour on F.Cu: ") && said.ends_with(" · filled"), "{said}");
        assert_eq!(copper_of(&session), ROUTED, "the pour joins RET alone");

        let mm = |v: i64| v as f64 / 1e6;
        let rects: Vec<[f64; 4]> = board.zones()[0]
            .polygons
            .iter()
            .map(|(layer, p)| {
                assert_eq!(layer, "F.Cu");
                let xs = p.iter().map(|q| mm(q[0]));
                let ys = p.iter().map(|q| mm(q[1]));
                [
                    xs.clone().fold(f64::MAX, f64::min),
                    ys.clone().fold(f64::MAX, f64::min),
                    xs.fold(f64::MIN, f64::max),
                    ys.fold(f64::MIN, f64::max),
                ]
            })
            .collect();
        assert!(!rects.is_empty());
        // Distance from a rectangle to the box [x0, x1] × [y0, y1].
        let apart = |r: &[f64; 4], [x0, y0, x1, y1]: [f64; 4]| {
            let dx = (r[0] - x1).max(x0 - r[2]).max(0.0);
            let dy = (r[1] - y1).max(y0 - r[3]).max(0.0);
            dx.hypot(dy)
        };
        for r in &rects {
            assert!(apart(r, [10.0, 7.54, 10.0, 7.54]) >= 0.9 + 0.5, "J1.2: {r:?}");
            assert!(apart(r, [10.0, 7.54, 16.0, 7.54]) >= 0.125 + 0.5, "SENSE: {r:?}");
            assert!(apart(r, [9.1, 4.1, 10.9, 5.9]) >= 0.5, "J1.1: {r:?}");
            assert!(apart(r, [16.0, 7.54, 16.0, 7.54]) >= 0.4 + 0.5, "the via: {r:?}");
            assert!(r[0] >= 0.3 && r[1] >= 0.3 && r[2] <= 39.7 && r[3] <= 24.7, "edge: {r:?}");
        }
        let covers = |x: f64, y: f64| rects.iter().any(|r| r[0] < x && x < r[2] && r[1] < y && y < r[3]);
        assert!(covers(11.15, 10.08), "a spoke crosses the gap along x");
        assert!(covers(10.03, 11.15), "a spoke crosses the gap along y");
        let d = 1.15 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(!covers(10.0 + d, 10.08 + d), "the gap between spokes holds no copper");
        let j13 = PadRef {
            footprint: uuid_of_part(&board, "J1"),
            pad: "3".to_owned(),
        };
        let islands = board.islands().unwrap_or_else(|e| panic!("{e}"));
        let reached = islands.iter().find(|i| i.pads.contains(&j13)).expect("J1.3 lies on copper");
        assert!(reached.items.iter().any(|i| matches!(i, lince_ecad::kicad::board::ItemRef::Zone(..))));

        // A keepout forbidding pours empties its rectangle in the same edit.
        let edits = add_keepout(&board, CARD_NAME, "F.Cu", "25,15; 35,20", "pours", &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        let board = board_in(&session);
        assert!(pour::pours_text(&board, ROUTER.edge).contains("keepout on F.Cu forbids pours"));
        let pour = board.zones().iter().find(|z| z.keepout.is_none()).expect("the pour stays");
        for (_, p) in &pour.polygons {
            let (x0, x1) = (p.iter().map(|q| q[0]).min().unwrap(), p.iter().map(|q| q[0]).max().unwrap());
            let (y0, y1) = (p.iter().map(|q| q[1]).min().unwrap(), p.iter().map(|q| q[1]).max().unwrap());
            assert!(!(x0 < 35_000_000 && x1 > 25_000_000 && y0 < 20_000_000 && y1 > 15_000_000), "{p:?}");
        }

        // A keepout forbidding tracks across RET's path refuses the route by name.
        let (ret, _) = pick_track(&board, [20_000_000, 10_080_000], "B.Cu").unwrap_or_else(|e| panic!("{e}"));
        let (edits, _) = track_op(TrackOp::Remove, &board, CARD_NAME, &ret, &typed("route"), &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        assert_eq!(remaining_of(&session), "1 left · RET J1.3 – R2.2 20 mm");
        let edits = add_keepout(&board_in(&session), CARD_NAME, "all", "18,9; 22,11", "tracks", &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        apply_all(&mut session, edits);
        let refused = route_selection(&board_in(&session), CARD_NAME, CARD_BOARD, None, "RET", 250_000, &mut ids)
            .expect_err("the keepout bars the only paths");
        assert!(refused.contains("which forbids tracks on B.Cu"), "{refused}");
        let (edits, what) = remove_zone(&board_in(&session), CARD_NAME, [20_000_000, 10_000_000])
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(what, "the keepout on F.Cu, B.Cu");
        apply_all(&mut session, edits);
        let (edits, said) = route_selection(&board_in(&session), CARD_NAME, CARD_BOARD, None, "RET", 250_000, &mut ids)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(said, "Route RET from J1.3 to R2.2: 1 track(s) on B.Cu");
        apply_all(&mut session, edits);
        assert_eq!(copper_of(&session), ROUTED);
        assert_eq!(
            refill_pours(&board_in(&session), CARD_NAME).expect_err("each edit refilled the pour"),
            "every pour's fill already matches its copper"
        );
    }

    /// 11, "Extend the top and bottom geometry … to ordered copper and dielectric layers …
    /// Apply the selected fabrication limits … Explain unsupported processes before release".
    /// On the card, `Select process` writes the fine-line preset into divider.kicad_pro under
    /// KiCad's own keys, `Board rules` checks against its limits, an unknown name is refused, and
    /// Undo takes the selection back to the editor's default. A four-layer board from the sheet
    /// is stated on its four-layer stack, and the basic two-layer process it falls back to cannot
    /// make it: that is named as a release block until a four-layer process is selected.
    #[test]
    fn a_selected_process_sets_the_limits_and_names_what_it_cannot_make() {
        let mut session = card();
        let default = chosen(&session).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((default.process.name.as_str(), default.from.as_deref()), (DEFAULT_PROCESS, None));
        let routed = board_in(&session);
        let before = session_rules(&session, &routed);
        let mut reports = PanelReports::default();
        let first = reports.read(&session, CARD_BOARD, &routed).clone();
        assert_eq!(first[0], before);
        assert!(!first[1].contains("release blocked"), "{}", first[1]);
        assert!(before.contains("2-layer standard: clearance 0.2 mm, width 0.2 mm"), "{before}");
        assert_eq!(release_blocks(&session, &routed, CARD_BOARD), Vec::<String>::new());

        let unknown = select_process(&session, "a shop").map(|_| ()).expect_err("no such process");
        assert!(unknown.starts_with("no process is called \"a shop\""), "{unknown}");

        let edit = select_process(&session, "6-layer HDI").unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, edit);
        let picked = chosen(&session).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(picked.from.as_deref(), Some("electronics/divider.kicad_pro"));
        assert_eq!(picked.process, process::preset("6-layer HDI").unwrap());
        let project = String::from_utf8(
            session.bytes_of("electronics/divider.kicad_pro").expect("the project file").to_vec(),
        )
        .expect("JSON text");
        assert!(project.contains("\"min_clearance\""), "{project}");
        assert!(project.contains("\"allow_blind_buried_vias\""), "{project}");
        let after = session_rules(&session, &board_in(&session));
        assert_eq!(reports.read(&session, CARD_BOARD, &routed)[0], after);
        assert!(after.contains("6-layer HDI: clearance 0.1 mm, width 0.1 mm, drill 0.15 mm"), "{after}");
        session.undo().unwrap();
        assert_eq!(chosen(&session).unwrap_or_else(|e| panic!("{e}")).from, None);

        assert_eq!(reports.read(&session, CARD_BOARD, &routed), &first);
        // A rule-only change must invalidate both panels despite identical board bytes.
        let path = "electronics/divider.kicad_dru";
        session.stage_source(path, b"(version 1)\n(rule".to_vec(), lince_ailuros_package::Role::Source).unwrap();
        let blocked = reports.read(&session, CARD_BOARD, &routed);
        assert!(blocked[0].contains("not read: electronics/divider.kicad_dru"), "{}", blocked[0]);
        assert!(blocked[1].contains("release blocked: electronics/divider.kicad_dru"), "{}", blocked[1]);
        session.unstage_source(path).unwrap();
        assert_eq!(reports.read(&session, CARD_BOARD, &routed), &first);

        // Four layers from the sheet: the standard four-layer cross-section, no tracks yet.
        let mut session = drawn_divider();
        let (path, name) = add_and_accept(&mut session, ["4", "40", "20", ""]);
        let read = |session: &Session| {
            BoardFile::parse(&name, session.bytes_of(&path).expect("the board")).expect("it reads")
        };
        let board = read(&session);
        assert_eq!(
            planes_text(&board),
            "1.6 mm: F.Cu 0.035 mm · prepreg FR4 0.2 mm εr 4.5 · In1.Cu 0.035 mm · core FR4 1.06 \
             mm εr 4.5 · In2.Cu 0.035 mm · prepreg FR4 0.2 mm εr 4.5 · B.Cu 0.035 mm · 0 track(s)"
        );
        assert_eq!(
            release_blocks(&session, &board, &path),
            [format!(
                "fabrication: {path}: the board has 4 copper layers; 2-layer standard laminates \
                 at most 2"
            )]
        );
        assert!(
            session_rules(&session, &board).contains(
                " · cannot make: the board has 4 copper layers; 2-layer standard laminates at most 2"
            ),
            "{}",
            session_rules(&session, &board)
        );
        let edit = select_process(&session, "4-layer standard").unwrap_or_else(|e| panic!("{e}"));
        apply(&mut session, edit);
        assert_eq!(release_blocks(&session, &read(&session), &path), Vec::<String>::new());
    }
}
