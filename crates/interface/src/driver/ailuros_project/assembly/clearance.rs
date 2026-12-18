//! **Connector clearance** (05 `connector_clearance`): the plug on the board against the housing
//! opening it passes through, in the board's frame, through the installed controls.
//!
//! The opening is `mechanical/opening.json` ([`lince_ailuros_project::opening`]): its centre along
//! x, its width and the plug's width, with the occurrence, the frame and the port the plug carries.
//! The plug's x is never stored with it: the plug is centred on its footprint's origin, so every
//! readout here reads that x from the PCB as the project holds it now. The footprint is found by
//! identity, never by label: the opening's occurrence and port resolve through `assembly/bindings`
//! to the bound footprint's UUID, or, before the board is bound, to the placement that answers to
//! the bound symbol's UUID.
//!
//! - `Opening` says what the file holds, `Plug` which footprint carries the plug and its x now.
//! - `Right gap` is the right wall's position minus the plug's right edge, and `Left gap` the
//!   plug's left edge minus the left wall's, each measured by
//!   [`lince_world::interference::clearance`] between the plug and that wall: positive is a
//!   clearance, negative an interference. Both are stated to 0.001 mm with how they are
//!   established.
//! - `Board terminals` is the board's physical copper partition ([`BoardFile::islands`]): which
//!   pads the copper joins, and on which nets, so a move that opens or shorts a terminal shows.
//! - `Board placement` is where the board's occurrences stand in the assembly.
//!
//! `Save opening` writes `mechanical/opening.json` alone, as one guarded edit: each of `Opening
//! centre x`, `Opening width`, `Plug width` (millimetres), `Opening occurrence`, `Opening frame` and
//! `Opening port` that is typed replaces that field, and an empty one keeps the file's. With no file
//! yet, all six are needed. Moving the footprint is the Board editor's `Move part`.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bindings::{self, Bindings};
use lince_ailuros_project::opening::{self, Opening};
use lince_ailuros_project::session::{Edit, Session};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::{BoardFile, PadRef};
use lince_scene::doc::Document;
use lince_world::interference::Clearance;

use super::super::{Castle, apply_edit, group, value};
use super::model;

const ELECTRONICS: &str = "electronics/";

/// Which wall of the opening a gap is measured to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wall {
    Left,
    Right,
}

/// The footprint that carries the plug, as the board holds it now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plug {
    /// The board's package path.
    pub(crate) board: String,
    /// Its reference designator, or its UUID when it has none.
    pub(crate) reference: String,
    pub(crate) uuid: String,
    /// Its origin along x in the board frame, millimetres.
    pub(crate) x_mm: f64,
    /// How the binding names it.
    pub(crate) through: String,
}

/// The opening the project holds, or why there is none to measure against.
pub(crate) fn opening_of(session: &Session) -> Result<Opening, String> {
    let bytes = session.bytes_of(opening::PATH).ok_or_else(|| {
        format!(
            "This project has no {} yet: type the opening and press Save opening.",
            opening::PATH
        )
    })?;
    opening::read(bytes).map_err(|e| format!("{} does not read: {e}", opening::PATH))
}

/// The project's port bindings and the source they were read from.
fn bindings_of(session: &Session) -> Result<(Bindings, String), String> {
    if let Some(bytes) = session.bytes_of(bindings::ONE_PATH) {
        return Bindings::read_one(bytes)
            .map(|set| (set, bindings::ONE_PATH.to_owned()))
            .map_err(|e| format!("{} does not read: {e}", bindings::ONE_PATH));
    }
    let files: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with(bindings::DIR_PATH))
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect();
    if files.is_empty() {
        return Err(format!(
            "the project binds no port yet: neither {} nor {} is present",
            bindings::ONE_PATH,
            bindings::DIR_PATH
        ));
    }
    Bindings::read_dir(&files)
        .map(|set| (set, bindings::DIR_PATH.to_owned()))
        .map_err(|e| format!("{} does not read: {e}", bindings::DIR_PATH))
}

/// The footprint that carries the opening's plug, read from the board now: the opening's
/// occurrence and port resolve through the bindings to a footprint UUID, or to the placement that
/// answers to the bound symbol before the board is bound.
pub(crate) fn plug_of(session: &Session, opening: &Opening) -> Result<Plug, String> {
    let (set, from) = bindings_of(session)?;
    let pair = format!("{}/{}", opening.occurrence, opening.port);
    let binding = set
        .get(&opening.occurrence, &opening.port)
        .ok_or_else(|| format!("{from} binds no port {pair}: bind the plug's port first"))?;
    let boards: Vec<&String> = session
        .sources()
        .keys()
        .filter(|p| p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))
        .collect();
    let board = match (&binding.board, boards.as_slice()) {
        (Some(name), _) => format!("{ELECTRONICS}{name}"),
        (None, [one]) => (*one).clone(),
        (None, []) => {
            return Err("this project has no board yet: press Add board from sheet first".into());
        }
        (None, _) => {
            return Err(format!(
                "{pair} names no board and the project has {} boards: bind the port to one",
                boards.len()
            ));
        }
    };
    let bytes = session
        .bytes_of(&board)
        .ok_or_else(|| format!("{pair} is bound to {board}, which the project does not hold"))?;
    let file = BoardFile::parse(&board[ELECTRONICS.len()..], bytes)
        .map_err(|e| format!("{board} does not read: {e}"))?;
    let (placement, through) = match (&binding.footprint_uuid, &binding.symbol_uuid) {
        (Some(uuid), _) => (
            file.placement(uuid).ok_or_else(|| {
                format!("{pair} is bound to footprint {uuid}, which {board} no longer holds")
            })?,
            format!("footprint {uuid} bound to {pair} in {from}"),
        ),
        (None, Some(symbol)) => (
            file.placements()
                .iter()
                .find(|p| p.symbol_uuid() == Some(symbol.as_str()))
                .ok_or_else(|| {
                    format!("{pair} is bound to symbol {symbol}, which no footprint of {board} answers to")
                })?,
            format!("the footprint of symbol {symbol} bound to {pair} in {from}"),
        ),
        (None, None) => {
            return Err(format!("{pair} is bound to neither a symbol nor a footprint yet"));
        }
    };
    Ok(Plug {
        board,
        reference: placement
            .reference()
            .map_or_else(|| placement.uuid.clone(), str::to_owned),
        uuid: placement.uuid.clone(),
        x_mm: placement.at[0] as f64 / 1e6,
        through,
    })
}

/// The gap to one wall, measured between the plug centred at `x_mm` and that wall. The bodies are
/// the board frame's, not occurrences of the scene, so the witnesses carry no slot path.
pub(crate) fn gap(opening: &Opening, x_mm: f64, wall: Wall) -> Clearance {
    let envelope = lince_world::opening::Opening {
        occurrence: opening.occurrence.clone(),
        frame: opening.frame.clone(),
        port: opening.port.clone(),
        opening_centre_x_mm: opening.opening_centre_x_mm,
        opening_width_mm: opening.opening_width_mm,
        plug_width_mm: opening.plug_width_mm,
    };
    match wall {
        Wall::Right => envelope.right_gap(x_mm, &[], &[]),
        Wall::Left => envelope.left_gap(x_mm, &[], &[]),
    }
}

/// A gap to 0.001 mm with its sign: `+0.500 mm`, `−0.500 mm`, `0.000 mm`.
pub(crate) fn signed(mm: f64) -> String {
    let thousandths = (mm * 1000.0).round();
    if thousandths > 0.0 {
        format!("+{:.3} mm", thousandths / 1000.0)
    } else if thousandths < 0.0 {
        format!("\u{2212}{:.3} mm", -thousandths / 1000.0)
    } else {
        "0.000 mm".to_owned()
    }
}

/// What a gap establishes, from its whole interval.
fn verdict(c: &Clearance) -> &'static str {
    if c.clear() {
        "clear"
    } else if c.interfering() {
        "interference"
    } else {
        "neither clear nor interfering: the interval spans zero, so it needs a fit decision"
    }
}

pub(crate) fn opening_text(session: &Session) -> String {
    match opening_of(session) {
        Err(why) => why,
        Ok(o) => format!(
            "{} · occurrence {} · frame {} · port {} · opening centre x {} mm, {} mm wide · plug \
             {} mm wide",
            opening::PATH,
            o.occurrence,
            o.frame,
            o.port,
            model::mm(o.opening_centre_x_mm),
            model::mm(o.opening_width_mm),
            model::mm(o.plug_width_mm)
        ),
    }
}

pub(crate) fn plug_text(session: &Session) -> String {
    let found = opening_of(session).and_then(|o| plug_of(session, &o));
    match found {
        Err(why) => why,
        Ok(p) => format!(
            "{} on {} at x {} mm, read from the board now · {}",
            p.reference,
            p.board,
            model::mm(p.x_mm),
            p.through
        ),
    }
}

pub(crate) fn gap_text(session: &Session, wall: Wall) -> String {
    let o = match opening_of(session) {
        Ok(o) => o,
        Err(why) => return why,
    };
    let p = match plug_of(session, &o) {
        Ok(p) => p,
        Err(why) => return why,
    };
    let c = gap(&o, p.x_mm, wall);
    let half_opening = o.opening_width_mm / 2.0;
    let half_plug = o.plug_width_mm / 2.0;
    let edges = match wall {
        Wall::Right => format!(
            "right wall x {} mm − plug right edge x {} mm",
            model::mm(o.opening_centre_x_mm + half_opening),
            model::mm(p.x_mm + half_plug)
        ),
        Wall::Left => format!(
            "plug left edge x {} mm − left wall x {} mm",
            model::mm(p.x_mm - half_plug),
            model::mm(o.opening_centre_x_mm - half_opening)
        ),
    };
    format!(
        "{} · {} · {edges} · {} x {} mm",
        signed(c.gap_mm),
        verdict(&c),
        p.reference,
        model::mm(p.x_mm)
    )
}

/// The board's copper partition over its pads, in words.
pub(crate) fn terminals_of(board: &BoardFile) -> Result<String, String> {
    let islands = board.islands()?;
    let name = |pad: &PadRef| {
        let part = board
            .placement(&pad.footprint)
            .and_then(|p| p.reference())
            .map_or_else(|| pad.footprint.clone(), str::to_owned);
        format!("{part}.{}", pad.pad)
    };
    let mut groups: Vec<(Vec<String>, Vec<String>)> = islands
        .iter()
        .filter(|i| !i.pads.is_empty())
        .map(|i| {
            let mut pads: Vec<String> = i.pads.iter().map(&name).collect();
            pads.sort();
            (pads, i.nets.iter().cloned().collect())
        })
        .collect();
    groups.sort();
    let pads: usize = groups.iter().map(|(p, _)| p.len()).sum();
    let alone: Vec<String> = groups
        .iter()
        .filter(|(p, _)| p.len() == 1)
        .map(|(p, _)| p[0].clone())
        .collect();
    let joined: Vec<String> = groups
        .iter()
        .filter(|(p, _)| p.len() > 1)
        .map(|(p, nets)| {
            let on = match nets.as_slice() {
                [] => "on no net".to_owned(),
                [one] => format!("on {one}"),
                many => format!("on {}: a short", many.join(", ")),
            };
            format!("{} {on}", p.join(" "))
        })
        .collect();
    Ok(format!(
        "{pads} pads · {} connected group(s): {} · {} pad(s) alone{}",
        joined.len(),
        if joined.is_empty() {
            "none".to_owned()
        } else {
            joined.join(" | ")
        },
        alone.len(),
        if alone.is_empty() {
            String::new()
        } else {
            format!(": {}", alone.join(" "))
        }
    ))
}

pub(crate) fn terminals_text(session: &Session) -> String {
    let found = opening_of(session).and_then(|o| plug_of(session, &o));
    let board = match found {
        Ok(p) => p.board,
        Err(why) => return why,
    };
    let Some(bytes) = session.bytes_of(&board) else {
        return format!("the project does not hold {board}");
    };
    BoardFile::parse(&board[ELECTRONICS.len()..], bytes)
        .and_then(|file| terminals_of(&file))
        .map(|said| format!("{board}: {said}"))
        .unwrap_or_else(|why| format!("{board} does not read: {why}"))
}

/// Where each occurrence of a board stands in the assembly, millimetres and degrees about z.
pub(crate) fn placement_text(session: &Session) -> String {
    let doc: &Document = session.scene();
    let placement = match model::assembly(doc) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return "The project has no assembly yet: the board has no place in one.".to_owned();
        }
        Err(why) => return why,
    };
    let poses = match model::poses(doc, placement, &model::Travel::new()) {
        Ok(poses) => poses,
        Err(why) => return why,
    };
    let boards: Vec<String> = model::members(doc, placement)
        .into_iter()
        .filter(|m| m.design.starts_with(ELECTRONICS) && m.design.ends_with(".kicad_pcb"))
        .filter_map(|m| {
            let pose = poses.get(&m.slot)?;
            let at = pose.metres().map(|v| model::mm(v * 1000.0));
            let [x, y, z, w] = pose.rotation;
            let turn = if x.abs() > 1e-9 || y.abs() > 1e-9 {
                format!("rotation ({x:.6}, {y:.6}, {z:.6}, {w:.6})")
            } else {
                format!(
                    "turned {}° about z",
                    model::mm((2.0 * z.atan2(w)).to_degrees())
                )
            };
            Some(format!(
                "occurrence {} ({}) at ({}, {}, {}) mm, {turn}",
                m.number, m.design, at[0], at[1], at[2]
            ))
        })
        .collect();
    if boards.is_empty() {
        "No board has an occurrence in the assembly: press Add occurrence with \
         electronics/<name>.kicad_pcb."
            .to_owned()
    } else {
        boards.join(" | ")
    }
}

/// What `Save opening` types, field by field; an empty field keeps the file's value.
#[derive(Clone, Debug, Default)]
pub(crate) struct Typed {
    pub(crate) centre: String,
    pub(crate) width: String,
    pub(crate) plug: String,
    pub(crate) occurrence: String,
    pub(crate) frame: String,
    pub(crate) port: String,
}

/// The bytes `Save opening` writes: the file as it stands with each typed field replaced, or a new
/// file when all six are typed, checked whole. An edit that changes nothing is refused.
pub(crate) fn edited(current: Option<&[u8]>, typed: &Typed) -> Result<Vec<u8>, String> {
    let length = |what: &str, text: &str| -> Result<Option<f64>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        super::decimal(what, text).map(|d| Some(d.to_f64()))
    };
    let name = |text: &str| {
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let centre = length("Opening centre x", &typed.centre)?;
    let width = length("Opening width", &typed.width)?;
    let plug = length("Plug width", &typed.plug)?;
    let (occurrence, frame, port) = (
        name(&typed.occurrence),
        name(&typed.frame),
        name(&typed.port),
    );
    let mut opening = match current {
        Some(bytes) => opening::read(bytes).map_err(|e| {
            format!(
                "{} does not read, so it is kept as it is: {e}",
                opening::PATH
            )
        })?,
        None => {
            let missing: Vec<&str> = [
                ("Opening centre x", centre.is_none()),
                ("Opening width", width.is_none()),
                ("Plug width", plug.is_none()),
                ("Opening occurrence", occurrence.is_none()),
                ("Opening frame", frame.is_none()),
                ("Opening port", port.is_none()),
            ]
            .into_iter()
            .filter(|(_, absent)| *absent)
            .map(|(what, _)| what)
            .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "the project has no {} yet, so every field is needed; type {}",
                    opening::PATH,
                    missing.join(", ")
                ));
            }
            Opening {
                occurrence: String::new(),
                frame: String::new(),
                port: String::new(),
                opening_centre_x_mm: 0.0,
                opening_width_mm: 0.0,
                plug_width_mm: 0.0,
            }
        }
    };
    if let Some(v) = centre {
        opening.opening_centre_x_mm = v;
    }
    if let Some(v) = width {
        opening.opening_width_mm = v;
    }
    if let Some(v) = plug {
        opening.plug_width_mm = v;
    }
    if let Some(v) = occurrence {
        opening.occurrence = v;
    }
    if let Some(v) = frame {
        opening.frame = v;
    }
    if let Some(v) = port {
        opening.port = v;
    }
    let bytes = opening.write().map_err(|e| e.to_string())?;
    if current == Some(bytes.as_slice()) {
        return Err("the opening is unchanged: type the field to change".to_owned());
    }
    Ok(bytes)
}

pub(crate) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "Connector clearance");
    let row = look::wrap_row(w, section);
    let centre = super::field(w, row, "Opening centre x", "", 70.);
    let width = super::field(w, row, "Opening width", "", 70.);
    let plug = super::field(w, row, "Plug width", "", 70.);
    let row = look::wrap_row(w, section);
    let occurrence = super::field(w, row, "Opening occurrence", "", 120.);
    let frame = super::field(w, row, "Opening frame", "", 100.);
    let port = super::field(w, row, "Opening port", "", 100.);
    {
        let v = view.clone();
        look::button(w, row, "Save opening", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = Typed {
                centre: look::field_text(w, centre),
                width: look::field_text(w, width),
                plug: look::field_text(w, plug),
                occurrence: look::field_text(w, occurrence),
                frame: look::field_text(w, frame),
                port: look::field_text(w, port),
            };
            let made = edited(shared.session.borrow().bytes_of(opening::PATH), &typed);
            match made {
                Err(why) => v.say(w, format!("Save opening: {why}")),
                Ok(bytes) => apply_edit(
                    w,
                    &v,
                    &shared,
                    "Save opening",
                    Edit::Source {
                        path: opening::PATH.to_owned(),
                        bytes,
                    },
                ),
            }
        });
    }
    let line = |w: &mut World, name: &str, text: fn(&Session) -> String| {
        let v = view.clone();
        value(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            Arc::from(text(&session))
        });
    };
    line(w, "Opening", opening_text);
    line(w, "Plug", plug_text);
    line(w, "Right gap", |s| gap_text(s, Wall::Right));
    line(w, "Left gap", |s| gap_text(s, Wall::Left));
    line(w, "Board terminals", terminals_text);
    line(w, "Board placement", placement_text);
}

#[cfg(test)]
mod tests;
