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
//! to `Move X`, `Move Y` millimetres on its face and turn, one guarded edit; an anchor off the
//! board outline is refused. Every track start on one of the part's pads moves with it, keeping
//! its identity, so a net routed to the part stays joined; the far end of each track stays, and
//! `Board` says whether each net is still joined.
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
use lince_ecad::kicad::board::{BoardFile, DiscrepancyKind, PadRef};
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::local_terminal;
use lince_ecad::kicad::edit::{self as kicad_edit, Change, Target};
use lince_ecad::kicad::layout;
use lince_ecad::kicad::sheet::PinId;
use lince_ecad::kicad::new_board::{MAX_TRACK, MIN_TRACK, RouteRequest, Stack, route_net};
use lince_ecad::kicad::frame;
use lince_ecad::kicad::{Identities, Side as Placed, mm_to_nm, nm_to_mm};
use lince_ecad::routing::{self, View};
use lince_ecad::{Point, Side};

use super::library::draw::{Canvas, Fit, blank_png};
use super::{Castle, Shared, caption, group};

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";
/// The board drawing, pixels: the front on the left, the back on the right.
pub(super) const DRAWING: [u32; 2] = [480, 200];

const EDGE: [u8; 4] = [210, 210, 215, 255];
const FRONT: [u8; 4] = [196, 140, 72, 255];
const BACK: [u8; 4] = [90, 140, 200, 255];
const PICKED: [u8; 4] = [236, 120, 110, 255];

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
fn board_of(shared: &Shared) -> Option<Result<(String, String, BoardFile), String>> {
    let session = shared.session.borrow();
    let (path, staged) = session
        .sources()
        .iter()
        .find(|(p, _)| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))?;
    let name = path[ELECTRONICS.len()..].to_owned();
    Some(BoardFile::parse(&name, &staged.bytes).map(|b| (path.clone(), name, b)))
}

/// The board, or why there is none to act on.
fn the_board(shared: &Shared) -> Result<(String, String, BoardFile), String> {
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
    match layout::design(board) {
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

/// The stack from the front face down, each copper layer with the tracks and vias on it by net.
pub(super) fn section_text(board: &BoardFile) -> String {
    let copper = board.copper_layers();
    let stack = match copper.len() {
        2 => Stack::Two,
        4 => Stack::Four,
        n => return format!("a stack of {n} copper layers, which this view does not section"),
    };
    let mut out = Vec::new();
    for (layer, thickness) in stack.section() {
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
    let layout = layout::design(board)?;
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
    let pin = board.cross_probe(pad.clone()).ok_or_else(|| {
        format!(
            "pad {} of placement {} answers to no sheet pin: its placement has no path",
            pad.pad, pad.footprint
        )
    })?;
    let sheet = super::circuit::sheet(session)?;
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
    let parts = || -> Result<_, String> {
        lince_ecad::kicad::circuit::ProjectSheet::read(files)?.parts()
    };
    let (part, number) = match selected {
        Some(ObjectKey::BoardPad {
            board: on,
            footprint,
            pad,
        }) if on == path => {
            let placement = board
                .placement(footprint)
                .ok_or_else(|| format!("the board has no placement {footprint}"))?;
            let reference = placement
                .reference()
                .ok_or_else(|| format!("placement {footprint} has no reference"))?;
            let part = parts()?
                .into_iter()
                .find(|p| p.reference == reference)
                .ok_or_else(|| format!("the sheet has no part {reference}"))?;
            (part, pad.clone())
        }
        Some(ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin,
        }) => {
            let Some(part) = parts()?.into_iter().find(|p| {
                p.pins
                    .values()
                    .any(|id| &id.path == sheet_path && &id.symbol == symbol)
            }) else {
                return Ok(None);
            };
            (part, pin.clone())
        }
        _ => return Ok(None),
    };
    let terminal = local_terminal(files, &part.symbol, &number)?.ok_or_else(|| {
        format!("{} {} has no terminal {number}", part.reference, part.symbol)
    })?;
    let Some(placement) = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(part.reference.as_str()))
    else {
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
    let width = field(w, row, "Outline width", "40", 60.);
    let height = field(w, row, "Outline height", "20", 60.);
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
    let drawing = w.image_from_bytes(Arc::<[u8]>::from(blank_png(DRAWING)));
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
                    match lince_ailuros_project::bindings::of_project(
                        shared.session.borrow().sources(),
                    ) {
                        Ok(bindings) => bindings_text(&bindings, &name, &board),
                        Err(why) => format!("the bindings cannot be read: {why}"),
                    }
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
            let edits = (|| -> Result<Vec<kicad_edit::Edit>, String> {
                let (_, name, board) = the_board(&shared)?;
                let via = match (t[5].trim(), t[6].trim()) {
                    ("", "") => None,
                    (x, y) => Some([length("via x", x)?, length("via y", y)?]),
                };
                let request = RouteRequest {
                    net: t[0].trim().to_owned(),
                    from: t[1].trim().to_owned(),
                    to: t[2].trim().to_owned(),
                    layers: (t[3].trim().to_owned(), t[4].trim().to_owned()),
                    via,
                    width: length("track width", &t[7])?,
                };
                route_net(&board, &name, &request, &mut Identities::fresh())
            })();
            match edits {
                Err(why) => v.say(w, format!("Not routed: {why}")),
                Ok(edits) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Route {} from {} to {}", t[0].trim(), t[1].trim(), t[2].trim()),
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
    {
        let v = view.clone();
        look::button(w, row, "Add track", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = ends.map(|f| look::field_text(w, f));
            let [named, layer, wide] = [net, first, track].map(|f| look::field_text(w, f));
            let laid = the_board(&shared).and_then(|(_, name, board)| {
                let ends = [
                    [length("track from x", &t[0])?, length("track from y", &t[1])?],
                    [length("track to x", &t[2])?, length("track to y", &t[3])?],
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
        let v = view.clone();
        look::button(w, row, "Move part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reference = look::field_text(w, part).trim().to_owned();
            let typed = [move_x, move_y].map(|f| look::field_text(w, f));
            let moved = the_board(&shared).and_then(|(_, name, board)| {
                let to = [length("move x", &typed[0])?, length("move y", &typed[1])?];
                move_part(&board, &name, &reference, to).map(|edits| (edits, to))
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
/// `layer`, written with the net name `net` (none when empty) and `width` nm wide. The name is
/// what the file says, not what the copper joins: a track named SENSE laid onto RET is still a
/// short in [`copper_text`]. Refused when its ends are one point or off the outline, its layer is
/// not copper of this board, or its width is out of range.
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
    let outline = layout::design(board)?.design.board;
    for p in [start, end] {
        if (0..2).any(|k| p[k] < outline.min[k] || p[k] > outline.max[k]) {
            return Err(format!(
                "({}, {}) mm is off the board outline",
                nm_to_mm(p[0]),
                nm_to_mm(p[1])
            ));
        }
    }
    let net = net.trim();
    Ok(kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Root,
        change: Change::AddSegment {
            start,
            end,
            width,
            layer: layer.to_owned(),
            net: (!net.is_empty()).then(|| net.to_owned()),
            uuid: ids.next(),
        },
    })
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
        Ok((board.compare_checked(sheet.graph())?, board.islands()?))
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
pub(super) fn bindings_text(bindings: &Bindings, name: &str, board: &BoardFile) -> String {
    let mut lines = Vec::new();
    for b in bindings.records() {
        let port = format!("{}.{}", b.occurrence, b.port);
        let (Some(symbol), Some(pin)) = (&b.symbol_uuid, &b.pin) else {
            lines.push(format!("{port} → no sheet pin yet"));
            continue;
        };
        let found = board
            .cross_probe_pin(&PinId::root(symbol, pin))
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

/// The edits that move part `reference` of `board` (the KiCad file `name`) to `to`, on the face
/// and at the turn it already has, with every track start on one of its pads: a segment end that
/// sits on a pad of the part, on a layer that pad reaches, moves with the pad and keeps its
/// identity, width, layer and net (Divider, "Move J1 to (11, 5) and move its three track starts
/// with it"). The far end of each track stays where it is. Refused when the board has no such
/// part or `to` is off the board outline.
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
    let outline = layout::design(board)?.design.board;
    if (0..2).any(|k| to[k] < outline.min[k] || to[k] > outline.max[k]) {
        return Err(format!(
            "({}, {}) mm is off the board outline ({}, {})–({}, {}) mm",
            nm_to_mm(to[0]),
            nm_to_mm(to[1]),
            nm_to_mm(outline.min[0]),
            nm_to_mm(outline.min[1]),
            nm_to_mm(outline.max[0]),
            nm_to_mm(outline.max[1])
        ));
    }
    let mut edits = vec![kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Placement {
            uuid: placement.uuid.clone(),
        },
        change: Change::MoveFootprint {
            to,
            rotation_mdeg: placement.rotation_mdeg,
            side: placement.side,
        },
    }];
    // Same face and turn, so every pad moves by the anchor's own offset.
    let by = [to[0] - placement.at[0], to[1] - placement.at[1]];
    let copper = board.copper_layers();
    let on_pad = |point: Point, layer: &str| {
        placement
            .footprint
            .pads
            .iter()
            .any(|pad| {
                placement.pad_at(pad) == point
                    && pad.copper_layers(&copper).iter().any(|l| l == layer)
            })
    };
    let shifted = |point: Point| [point[0] + by[0], point[1] + by[1]];
    for segment in board.segments() {
        let (start, end) = (
            on_pad(segment.start, &segment.layer),
            on_pad(segment.end, &segment.layer),
        );
        if !start && !end {
            continue;
        }
        edits.push(kicad_edit::Edit {
            file: name.to_owned(),
            target: Target::Segment {
                uuid: segment.uuid.clone(),
            },
            change: Change::MoveSegment {
                start: if start { shifted(segment.start) } else { segment.start },
                end: if end { shifted(segment.end) } else { segment.end },
            },
        });
    }
    Ok(edits)
}

/// The board seen from the front (left) and from the back (right, mirrored left to right), with
/// every `picked` pad boxed on each face it is on.
pub(super) fn draw(board: &BoardFile, picked: &[PadRef]) -> Arc<[u8]> {
    let mut canvas = Canvas::new(DRAWING);
    let Ok(layout) = layout::design(board) else {
        return canvas.done();
    };
    let outline = layout.design.board;
    let copper = board.copper_layers();
    let (front_layer, back_layer) = (
        copper.first().cloned().unwrap_or_default(),
        copper.last().cloned().unwrap_or_default(),
    );
    for (centre, layer, mirrored) in [(120, &front_layer, false), (360, &back_layer, true)] {
        let fit = Fit::new(outline.min, outline.max, [220., 180.], [centre, 100], false);
        let at = |p: Point| {
            let p = if mirrored {
                [outline.min[0] + outline.max[0] - p[0], p[1]]
            } else {
                p
            };
            fit.at(p)
        };
        canvas.rect(at(outline.min), at(outline.max), EDGE, false);
        let colour = if mirrored { BACK } else { FRONT };
        for s in board.segments().iter().filter(|s| &s.layer == layer) {
            canvas.line(at(s.start), at(s.end), colour);
        }
        for via in board.vias() {
            let c = at(via.at);
            canvas.disc(c, fit.length(via.size / 2).max(2), colour, false);
            canvas.plot(c[0], c[1], colour);
        }
        for placement in board.placements() {
            for pad in &placement.footprint.pads {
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

    fn copper_of(session: &Session) -> String {
        let sheet = super::super::circuit::sheet(session).expect("the sheet reads");
        copper_text(&sheet, &board_in(session))
    }

    fn bindings_of(session: &Session) -> String {
        let bindings = lince_ailuros_project::bindings::of_project(session.sources())
            .expect("the bindings read");
        bindings_text(&bindings, CARD_NAME, &board_in(session))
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
        // J1.2's binding is found on the new board by its sheet terminal alone; the layout
        // fields it stored name the card's placement, which this board replaced, and are named.
        assert_eq!(
            bindings_of(&session),
            "head-test.sense → J1.2 on the front · its stored footprint \
             9a510d2b-744a-40a6-aaeb-000000000100 is not this placement: rebind it"
        );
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
}
