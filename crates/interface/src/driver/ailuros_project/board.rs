//! The **Board** editor (11): a board added from the project's sheet, seen on both faces, a net
//! routed across layers, the cross-section, a pad picked on either face and a jump to its sheet
//! pin.
//!
//! `Add board from sheet` takes the selected `Stack` (2 or 4 copper layers), the `Outline width`
//! and `Outline height` in millimetres and any `Footprints` other than the ones the symbols name
//! (`R1=Ailuros:R_Other`), and writes `electronics/<project>.kicad_pcb` as one guarded journal edit
//! ([`lince_ecad::kicad::new_board`]): every part of the sheet placed once, every pad on the net
//! of its sheet pin, read back by the board codec before it is published.
//!
//! `Route net` lays one net from pad to pad: a track on the `First layer`, a through via at `Via
//! X`, `Via Y` when the route changes layer, and a track on the `Last layer`. A pad that is not on
//! the net, or a track on a layer its pad does not reach, is refused by name. `Flip part` turns a
//! part over onto the other face through the KiCad writer's own flip. `Move part` moves the `Part`
//! to `Move X`, `Move Y` millimetres on its face and turn, one guarded edit; an anchor off the
//! board outline is refused. A move changes copper: the nets each pad carries stay, the tracks to
//! it do not follow, and `Board` says which nets are then open.
//!
//! The `Board drawing` shows the board twice: on the left as seen from the front, on the right as
//! seen from the back, mirrored as a person turning the board over sees it. A pad drawn filled is on
//! that face; a through-hole land is ringed on both; a pad on the other face is not drawn; a track
//! is a line and a via a ring with a dot. The selected terminal is boxed on every face it is on:
//! every pad of the function the one selection names, whether that is a pad of the board or a
//! sheet pin of a part placed on it, so a repeated ground or an exposed thermal pad shows with its
//! pin, and a flipped part's pads show on the back. `Board terminal` names it. `Board` states
//! the placements, their faces and whether each net is joined in copper, and `Cross-section` the
//! stack from the front down with what lies on each copper layer.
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

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Edit;
use lince_content::image::ImageFit;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::{BoardFile, PadRef};
use lince_ecad::kicad::component::local_terminal;
use lince_ecad::kicad::edit::{self as kicad_edit, Change, Target};
use lince_ecad::kicad::layout;
use lince_ecad::kicad::new_board::{
    BoardPlan, RouteRequest, Stack, add_board_from_sheet, route_net,
};
use lince_ecad::kicad::{Identities, mm_to_nm, nm_to_mm};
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
                face(p.side),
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
            face(placement.side),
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
            let files = super::circuit::kicad_files(&shared.session.borrow());
            let made = BoardPlan::parse(&t[0], &t[1], &t[2], &t[3])
                .and_then(|plan| add_board_from_sheet(&files, &plan, &mut Identities::fresh()));
            match made {
                Err(why) => v.say(w, format!("No board was added: {why}")),
                Ok(new) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Add board from sheet: {}", new.placed.join("; ")),
                    Edit::Source {
                        path: format!("{ELECTRONICS}{}", new.file),
                        bytes: new.text.into_bytes(),
                    },
                ),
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
            let flip = the_board(&shared).and_then(|(_, name, board)| {
                let placement = board
                    .placements()
                    .iter()
                    .find(|p| p.reference() == Some(reference.as_str()))
                    .ok_or_else(|| format!("the board has no part {reference:?}"))?;
                let onto = placement.side.flipped();
                Ok((
                    onto,
                    kicad_edit::Edit {
                        file: name,
                        target: Target::Placement {
                            uuid: placement.uuid.clone(),
                        },
                        change: Change::flip(placement.at, placement.rotation_mdeg, onto),
                    },
                ))
            });
            match flip {
                Err(why) => v.say(w, format!("Not flipped: {why}")),
                Ok((onto, edit)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Flip {reference} onto the {}", face(onto)),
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
                move_part(&board, &name, &reference, to).map(|edit| (edit, to))
            });
            match moved {
                Err(why) => v.say(w, format!("Not moved: {why}")),
                Ok((edit, to)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Move {reference} to ({}, {}) mm",
                        nm_to_mm(to[0]),
                        nm_to_mm(to[1])
                    ),
                    Edit::Sheet(edit),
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
                let pin = board.cross_probe(pad.clone()).ok_or_else(|| {
                    format!(
                        "pad {} of placement {} answers to no sheet pin: its placement has no \
                         path",
                        pad.pad, pad.footprint
                    )
                })?;
                let sheet = super::circuit::sheet(&shared.session.borrow())?;
                let label = sheet.label(&pin).ok_or_else(|| {
                    format!(
                        "the sheet has no symbol {} for pad {}",
                        pin.symbol, pad.pad
                    )
                })?;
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

/// The edit that moves part `reference` of `board` (the KiCad file `name`) to `to`, on the face
/// and at the turn it already has. Refused when the board has no such part or `to` is off the
/// board outline.
pub(super) fn move_part(
    board: &BoardFile,
    name: &str,
    reference: &str,
    to: Point,
) -> Result<kicad_edit::Edit, String> {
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
    Ok(kicad_edit::Edit {
        file: name.to_owned(),
        target: Target::Placement {
            uuid: placement.uuid.clone(),
        },
        change: Change::MoveFootprint {
            to,
            rotation_mdeg: placement.rotation_mdeg,
            side: placement.side,
        },
    })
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

    /// The board view's words on a new two-layer divider board, worked out by hand: J1, R1 and R2
    /// in a row on the front, nothing joined; then a pick on the back finds nothing until R2 is
    /// flipped, and finds R2.1 once it is.
    #[test]
    fn the_board_view_states_faces_nets_and_section_and_picks_either_face() {
        let plan = BoardPlan::parse("2", "40", "20", "").expect("a plan");
        let new = add_board_from_sheet(&sheet_only(), &plan, &mut Identities::seeded("view"))
            .expect("a board");
        let board = BoardFile::parse(&new.file, new.text.as_bytes()).expect("parsed");
        assert_eq!(
            board_text(&new.file, &board),
            "divider.kicad_pcb · 2 copper layers (F.Cu, B.Cu) · J1 front at (5.9, 7.46) mm, \
             R1 front at (12.4, 11.27) mm, R2 front at (18.6, 11.27) mm · nets: RET open in 2 \
             pieces, SENSE open in 3 pieces, VIN open in 2 pieces"
        );
        assert_eq!(
            section_text(&board),
            "F.Cu 0.035 mm: no tracks · core 1.53 mm · B.Cu 0.035 mm: no tracks"
        );
        let at = [mm_to_nm("18.6", "x").expect("x"), mm_to_nm("11.27", "y").expect("y")];
        assert_eq!(pick_pad(&board, at, Side::Bottom), Ok(None));
        let Ok(Some((uuid, pad, reference))) = pick_pad(&board, at, Side::Top) else {
            panic!("R2.1 is on the front");
        };
        assert_eq!((pad.as_str(), reference.as_str()), ("1", "R2"));

        let r2 = board.placement(&uuid).expect("R2");
        let mut files = BTreeMap::from([(
            new.file.clone(),
            lince_ecad::kicad::sexpr::Source::parse(&new.file, board.bytes()).expect("source"),
        )]);
        let staged = kicad_edit::apply(
            &mut files,
            &[kicad_edit::Edit {
                file: new.file.clone(),
                target: Target::Placement { uuid: uuid.clone() },
                change: Change::flip(r2.at, r2.rotation_mdeg, Side::Bottom),
            }],
        )
        .expect("flipped");
        let flipped = BoardFile::parse(&new.file, &staged.bytes[&new.file]).expect("parsed");
        assert!(board_text(&new.file, &flipped).contains("R2 back at (18.6, 11.27) mm"));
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
        let sheet_files = sheet_only();
        let r2_pin = lince_ecad::kicad::circuit::ProjectSheet::read(&sheet_files)
            .and_then(|sheet| sheet.parts())
            .expect("the divider sheet reads")
            .into_iter()
            .find(|p| p.reference == "R2")
            .and_then(|p| p.pins.get("1").cloned())
            .expect("R2 pin 1");
        let path = format!("{ELECTRONICS}{}", new.file);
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
        let moved = move_part(&flipped, &new.file, "R2", to).expect("a move");
        let mut files = BTreeMap::from([(
            new.file.clone(),
            lince_ecad::kicad::sexpr::Source::parse(&new.file, flipped.bytes()).expect("source"),
        )]);
        let staged = kicad_edit::apply(&mut files, &[moved]).expect("moved");
        let after = BoardFile::parse(&new.file, &staged.bytes[&new.file]).expect("parsed");
        let r2_after = after.placement(&picked.footprint).expect("R2");
        let r2_before = flipped.placement(&picked.footprint).expect("R2");
        assert_eq!(r2_after.at, to);
        assert_eq!(r2_after.side, Side::Bottom);
        assert_eq!(r2_after.nets, r2_before.nets);
        assert!(board_text(&new.file, &after).contains("R2 back at (30, 10) mm"));
        assert_eq!(
            move_part(&flipped, &new.file, "R2", [to[0] * 2, to[1]]).map(|_| ()),
            Err("(60, 10) mm is off the board outline (0, 0)–(40, 20) mm".to_owned())
        );
        assert_eq!(
            move_part(&flipped, &new.file, "R9", to).map(|_| ()),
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
}
