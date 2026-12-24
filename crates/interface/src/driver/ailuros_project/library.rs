//! The **Library** editor: a new component, the behavior it acquires, a draft and a published
//! revision (09, Behavior).
//!
//! **New component** opens a component in the project library and these controls draw it, in the
//! order 09 gives: `Draw body` draws the symbol, `Add pin` numbers its pins, `Add pad` sketches the
//! package's pads, `Measured outline` records the body as measured, `Enter limits` takes the
//! package limits with their units, and `Map terminal` lands a pin on a pad. The terminal map is
//! explicit beyond one pin on one pad: `Set unit` draws a pin in a unit of a split symbol, `Join
//! pad` lands one more pad (a repeated ground, an exposed thermal pad) on a pin's function through
//! a hidden pin stacked under it, `Add alternate` lists a configurable pin's other functions, and
//! `Leave pad unused` marks a contact open by design. `Terminals` lists every function with its
//! pins, pads, unit, alternates and model port. `Select terminal` selects one by a pin or pad
//! number: both drawings box it, and once the part is on the sheet it becomes the project's one
//! selection, the pin's sheet terminal, which the board view boxes on every face its pads are on.
//! A sheet pin or a board pad of this part selected elsewhere is boxed here too. `Link solid` offers
//! the solids the project already carries: its STEP files and every 04 part (`New part`,
//! `mechanical/<name>.json`) whose features build a body. A STEP file becomes KiCad's 3D model; a
//! 04 part is named on the symbol, and the measured outline stays the body KiCad shows until 04
//! exports accepted solids as STEP. With no solid at all the measured outline stands for the body. `Align body` turns
//! the linked solid by a quarter turn and places it on the footprint; a 04 part is measured from
//! its rebuilt features and compared edge by edge with the measured outline. `Reserve space` keeps
//! a courtyard around the part and a height above it free to place and remove it, and `Land
//! pattern` states every land, the pitch, the span, the body and the courtyard in millimetres. The `Component drawing` shows the symbol, the package and one line from every
//! pin to its pad, so the terminal map is seen, not only listed. `Preview in new sheet` places the
//! symbol on a new sheet and reads it back; `Accept library edit` publishes the symbol, the
//! footprint and any missing library table as one guarded journal edit, and only for the draft
//! exactly as it was last previewed. A refused command changes nothing in the draft.
//!
//! **Parts library** opens a personal, project or supplier library through a folder grant, searches
//! and inspects it, keeps a part in the project as its offline copy and reviews a newer release of
//! it three ways ([`catalogue`]).
//!
//! The drawing and its checks are [`lince_ecad::kicad::component`]'s; this module reads the
//! builder's fields, keeps the draft between presses and shows what the model says.
//!
//! A family, an orderable variant and a model revision change independently, so this editor keeps
//! them apart: `Behavior` writes the family's `ailuros.behavior/1` model for the typed `Model
//! value` (a resistor value, or the variable resistor with a wiper) and links this variant to it
//! through the variant's own `Terminal map`, checked against the model's port order
//! ([`behavior`]); `Save draft` keeps the work private; `Publish revision` writes the model as
//! `experiments/<id>.json`, once: a second package of the same value selects the same file, and
//! `Accept library edit` names the published model and the map on the symbol.
//!
//! **An unsupported model is refused by name, and placement survives it.** A swapped wiper pin, a
//! dimension mismatch, a division by zero, an unknown evaluator, an over-budget graph or a missing
//! dependency names the failing object and field, keeps the previous revision, and leaves the part
//! placeable: a refused model never becomes zero resistance, zero load or a passed check.

mod behavior;
#[cfg(test)]
pub(crate) use behavior::blink::lamp as blink_sheet;
#[cfg(test)]
pub(crate) fn test_linear_track() -> (String, Vec<u8>) {
    let track = behavior::author(
        behavior::Family::Potentiometer,
        "10 kΩ",
        lince_mixed_signal::behavior::EVALUATORS[0],
    )
    .expect("the same linear potentiometer as the timing case");
    (track.file, track.bytes)
}
pub(crate) use behavior::composer::granted as model_granted;
mod ratings;
mod orders;
pub(crate) use orders::Orders;
mod substitute;
mod catalogue;
pub(super) mod draw;

pub(crate) use catalogue::folder_granted;

use std::cell::RefCell;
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
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::{
    ALIGN_TOLERANCE, ComponentDraft, DraftTerminal, LEADS_ONLY, LIBRARY, LibraryFiles, LimitKind,
    PinSide, SOLID_PROPERTY, SheetPreview, SolidKind, library_contents, local_parts, solid_kind,
    terminal_line,
};
use lince_ecad::kicad::symbol::SymbolLibrary;
use lince_world::cad::history as features;
use lince_ecad::kicad::nm_to_mm;

use super::{Castle, Shared, caption, group};

/// Where the KiCad project of a package lives: the codec addresses its files below this.
const ELECTRONICS: &str = "electronics/";

/// The library editor's state for one session.
pub(crate) struct Library {
    /// The component being drawn, before it reaches the library.
    component: RefCell<Option<ComponentDraft>>,
    /// The draft exactly as it was last placed on a new sheet, with what the sheet read back.
    previewed: RefCell<Option<(ComponentDraft, SheetPreview)>>,
    /// The behavior last written and checked for the component being drawn.
    model: RefCell<Option<behavior::Authored>>,
    composer: RefCell<behavior::composer::Editor>,
    /// Why the last model was refused, when one was.
    refused: RefCell<Option<String>>,
    /// The pin or pad number of the terminal selected in this editor, for a part not yet placed.
    terminal: RefCell<Option<String>>,
    /// The parts library opened here, its search, the part inspected and the update under review.
    parts: catalogue::Parts,
}

impl Library {
    pub(crate) fn new() -> Library {
        Library {
            component: RefCell::default(),
            previewed: RefCell::default(),
            model: RefCell::default(),
            composer: RefCell::default(),
            refused: RefCell::default(),
            terminal: RefCell::default(),
            parts: catalogue::Parts::default(),
        }
    }
}

/// A labelled text field in `row`.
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

/// Runs `act` on a copy of the component being drawn and keeps the copy only when `act`
/// succeeds, so a refused command leaves the draft exactly as it was.
fn change(
    w: &mut World,
    v: &Rc<Castle>,
    act: impl FnOnce(&mut ComponentDraft) -> Result<String, String>,
) {
    let Some(shared) = v.shared(w) else {
        return v.say(w, "Open or start a project first.");
    };
    let said = {
        let mut slot = shared.work.library.component.borrow_mut();
        match slot.as_mut() {
            None => Err(
                "press New component first: there is no component being drawn".to_owned(),
            ),
            Some(draft) => {
                let mut next = draft.clone();
                let said = act(&mut next);
                if said.is_ok() {
                    *draft = next;
                }
                said
            }
        }
    };
    shared.changed(w);
    match said {
        Ok(text) => v.say(w, text),
        Err(why) => v.say(w, format!("Refused, and the draft is unchanged: {why}")),
    }
}

/// The terminal of `draft` that the drawings box: a sheet pin or a board pad of a placed instance
/// of this part when the one selection is one, else the terminal selected in this editor.
fn shown_terminal(shared: &Shared, draft: &ComponentDraft) -> Option<DraftTerminal> {
    let lib_id = format!("{LIBRARY}:{}", draft.name);
    let files = kicad_files(shared);
    let from_selection = (|| {
        let parts = ProjectSheet::read(&files).ok()?.parts().ok()?;
        let number = match shared.selected()?.key {
            ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            } => parts
                .iter()
                .any(|p| {
                    p.symbol == lib_id
                        && p.pins
                            .values()
                            .any(|id| id.path == sheet_path && id.symbol == symbol)
                })
                .then_some(pin)?,
            ObjectKey::BoardPad {
                board,
                footprint,
                pad,
            } => {
                let session = shared.session.borrow();
                let bytes = session.bytes_of(&board)?;
                let parsed = lince_ecad::kicad::board::BoardFile::parse(&board, bytes).ok()?;
                let reference = parsed.placement(&footprint)?.reference()?.to_owned();
                parts
                    .iter()
                    .any(|p| p.symbol == lib_id && p.reference == reference)
                    .then_some(pad)?
            }
            _ => return None,
        };
        draft.terminal(&number)
    })();
    from_selection.or_else(|| {
        let chosen = shared.work.library.terminal.borrow().clone()?;
        draft.terminal(&chosen)
    })
}

/// The sheet pin of `terminal` on the first placed instance of `draft`, as the project's one
/// selection, with the reference it is placed as. `None` while the part is on no sheet, or for a
/// contact left unused, which has no pin.
fn placed_pin(
    shared: &Shared,
    draft: &ComponentDraft,
    terminal: &DraftTerminal,
) -> Option<(ObjectRef, String)> {
    let lib_id = format!("{LIBRARY}:{}", draft.name);
    let parts = ProjectSheet::read(&kicad_files(shared)).ok()?.parts().ok()?;
    let part = parts.iter().find(|p| p.symbol == lib_id)?;
    let pin = terminal.pins.iter().find_map(|n| part.pins.get(n))?;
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
    .ok()?;
    Some((object, format!("{}.{}", part.reference, pin.number)))
}

/// A point in millimetres, as a builder reads it.
fn point(p: [i64; 2]) -> String {
    format!("({}, {}) mm", nm_to_mm(p[0]), nm_to_mm(p[1]))
}

/// The project's KiCad files, by their name inside the KiCad project.
fn kicad_files(shared: &Shared) -> BTreeMap<String, Vec<u8>> {
    shared
        .session
        .borrow()
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect()
}

/// Every part of the project's own library as a board would use it, read from the project's
/// files alone: each terminal's pin, pad, land and drill, or the finding that keeps the part off
/// a board (a pad with no pin, named with its line).
fn parts_text(files: &BTreeMap<String, Vec<u8>>) -> String {
    let parts = local_parts(files);
    if parts.is_empty() {
        return "no library part yet".to_owned();
    }
    parts
        .into_iter()
        .map(|(name, part)| match part {
            // A leaded part has leads where a board part has pads, and no footprint at all.
            Ok(part) if part.footprint == LEADS_ONLY => format!(
                "{name}: {}; no footprint, a breadboard takes the leads",
                part.terminals
                    .values()
                    .map(|t| format!(
                        "pin {} → lead {} at ({}, {}) mm, {} mm thick",
                        t.pin,
                        t.pads().join("+"),
                        nm_to_mm(t.offset[0]),
                        nm_to_mm(t.offset[1]),
                        nm_to_mm(t.diameter)
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Ok(part) => format!(
                "{name}: {}",
                part.terminals
                    .values()
                    .map(terminal_line)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Err(why) => why,
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How a linked 04 part becomes a 3D model KiCad reads: the Part group's `Export STEP` derives its
/// AP242 file (`mechanical/<part>.step`), and linking that file names it on the footprint.
fn step_export(path: &str) -> String {
    match lince_world::cad::exchange::part_of(path) {
        Some(part) => format!(
            "Export STEP in the Part group derives {} and that file is linked instead",
            lince_world::cad::exchange::step_path(part)
        ),
        None => "its STEP export is linked instead".to_owned(),
    }
}

/// Whether the project member `path` holding `bytes` is a solid a component may link, and what it
/// is: `None` when it is no solid at all (another `mechanical/` file, such as an opening);
/// `Some(Err)` for a 04 part that cannot be linked yet, with the reason; `Some(Ok)` with its kind
/// and a short description otherwise. A 04 part is read with `lince-world`'s own reader and
/// rebuilt: only a part whose features build a body is offered.
fn offer(path: &str, bytes: &[u8]) -> Option<Result<(SolidKind, String), String>> {
    match solid_kind(path)? {
        SolidKind::Step => Some(Ok((SolidKind::Step, "STEP".to_owned()))),
        SolidKind::Part => {
            let history = features::from_json(bytes).ok()?;
            Some(match features::rebuild(&history) {
                Err(failures) => Err(format!(
                    "the part does not rebuild: {}",
                    features::describe(&failures)
                )),
                Ok(built) if !built.has_body() => {
                    Err("the part has no body yet: extrude its sketch in 04 first".to_owned())
                }
                Ok(built) => {
                    let [x, y, z] = built.solid.extent_mm.map(|[lo, hi]| hi - lo);
                    Ok((
                        SolidKind::Part,
                        format!("04 part, {x} × {y} × {z} mm"),
                    ))
                }
            })
        }
    }
}

/// Every solid the project carries under `mechanical/`, with what [`offer`] says of it.
fn solids(shared: &Shared) -> Vec<(String, Result<(SolidKind, String), String>)> {
    shared
        .session
        .borrow()
        .sources()
        .iter()
        .filter_map(|(path, staged)| offer(path, &staged.bytes).map(|said| (path.clone(), said)))
        .collect()
}

/// The bounding box of the linked solid at `path`, nm, read from the project as it stands: a 04
/// part rebuilt by `lince-world`, or `None` for a STEP file, whose extent Lince does not read.
fn body_extent(shared: &Shared, path: &str) -> Result<Option<[[i64; 2]; 3]>, String> {
    if solid_kind(path) == Some(SolidKind::Step) {
        return Ok(None);
    }
    let session = shared.session.borrow();
    let staged = session
        .sources()
        .get(path)
        .ok_or_else(|| format!("{path} is no longer in this project: link a solid it carries"))?;
    measured(path, &staged.bytes).map(Some)
}

/// A 04 part's bounding box in its own frame, nm, from its feature history rebuilt.
fn measured(path: &str, bytes: &[u8]) -> Result<[[i64; 2]; 3], String> {
    let history =
        features::from_json(bytes).map_err(|e| format!("{path} is not a 04 part: {e}"))?;
    let built = features::evaluate(&history).map_err(|failures| {
        format!(
            "{path} does not rebuild: {}",
            features::describe(&failures)
        )
    })?;
    if !built.has_body() {
        return Err(format!(
            "{path} has no body yet: extrude its sketch in 04 first"
        ));
    }
    // 04 works in millimetres; the footprint in whole nanometres.
    let nm = |mm: f64| (mm * 1e6).round() as i64;
    Ok(built.solid.extent_mm.map(|[lo, hi]| [nm(lo), nm(hi)]))
}

/// Where the library of this project lives, resolved through its own tables.
fn library_files(shared: &Shared) -> Result<LibraryFiles, String> {
    let session = shared.session.borrow();
    LibraryFiles::resolve(
        session.bytes_of(&format!("{ELECTRONICS}sym-lib-table")),
        session.bytes_of(&format!("{ELECTRONICS}fp-lib-table")),
    )
}

/// Whether the project library already holds `name`: its footprint, or its symbol, which is all
/// a leaded part with no footprint is accepted as.
fn accepted(shared: &Shared, name: &str) -> bool {
    library_files(shared).is_ok_and(|files| {
        let session = shared.session.borrow();
        session
            .bytes_of(&format!("{ELECTRONICS}{}", files.footprint_file(name)))
            .is_some()
            || session
                .bytes_of(&format!("{ELECTRONICS}{}", files.symbols))
                .and_then(|bytes| SymbolLibrary::parse(&files.symbols, bytes).ok())
                .is_some_and(|library| library.symbol(name).is_some())
    })
}

/// The Library group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Library");
    catalogue::controls(w, section, view);
    {
        let v = view.clone();
        super::value(w, section, "Kept part changes", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(kept_changes_text(&shared.session.borrow()).as_str())
        });
    }
    component_controls(w, section, view);
    behavior_controls(w, section, view);
    ratings::controls(w,section,view);
    substitute::controls(w,section,view);
}

/// `Kept part changes` (09, "Keep a purchased part in Custom when it passes the relevant
/// checks"): each kept part whose pinned artifacts differ from the saved revision, with only the
/// checks its change asks for, and each placement whose physical unit was replaced, which owes
/// new installation evidence and nothing else. The part stays adopted in Custom throughout.
pub(crate) fn kept_changes_text(session: &lince_ailuros_project::session::Session) -> String {
    use lince_ailuros_project::{bench_devices, parts};
    let Ok(saved) = session.journal_sources() else {
        return "no saved revision to compare with".to_owned();
    };
    let now = session.sources();
    let mut lines = Vec::new();
    for (path, staged) in now {
        let Ok(place) = parts::place(path) else {
            continue;
        };
        if !matches!(place.member, parts::Member::Closure | parts::Member::Fork) {
            continue;
        }
        // A part kept since the save is new, not changed.
        let Some(before) = saved.get(path) else {
            continue;
        };
        if before == &staged.bytes {
            continue;
        }
        let name = format!("{}/{}", place.library, place.key);
        let (Ok(was), Ok(is)) = (parts::pinned(path, before), parts::pinned(path, &staged.bytes))
        else {
            lines.push(format!("{name}: its state does not read, so no check can be named"));
            continue;
        };
        let owed = parts::consequences(
            &parts::artifact_digests(&was),
            &parts::artifact_digests(&is),
        );
        if owed.is_empty() {
            lines.push(format!("{name} stays in Custom: what changed asks for no fresh check"));
        } else {
            let each: Vec<String> = owed
                .iter()
                .map(|(c, kind)| format!("{} ({kind} changed)", c.text()))
                .collect();
            lines.push(format!("{name} stays in Custom and owes {}", each.join(", ")));
        }
    }
    let devices = |bytes: &[u8]| bench_devices::read(bench_devices::PATH, bytes).ok();
    if let (Some(was), Some(is)) = (
        saved.get(bench_devices::PATH).and_then(|b| devices(b)),
        now.get(bench_devices::PATH).and_then(|s| devices(&s.bytes)),
    ) {
        for (placement, old, new) in parts::replaced_units(&was, &is) {
            lines.push(format!(
                "{placement}: unit {old} replaced by {new} owes {}; the design's checks stand",
                parts::Consequence::InstallationEvidence.text()
            ));
        }
    }
    if lines.is_empty() {
        "no kept part or bound unit changed since the saved revision".to_owned()
    } else {
        lines.join(" · ")
    }
}

/// **New component** and everything that draws it, previews it and accepts it.
fn component_controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    // Open a component in the project library.
    let row = look::wrap_row(w, section);
    let name = field(w, row, "New component name", "J1_Test", 150.);
    let prefix = field(w, row, "Reference prefix", "J", 60.);
    let open_row = row;
    // A new draft starts with the same form as the first one. In
    // particular the previous package's last pin and drilled pad are
    // never proposed as the new part's first terminal.
    let mut defaults = Vec::new();
    let mut field = |w: &mut World, row, name: &str, initial: &'static str, width| {
        let node = field(w, row, name, initial, width);
        defaults.push((node, initial));
        node
    };

    // Draw the symbol.
    let row = look::wrap_row(w, section);
    let width = field(w, row, "Body width", "5.08", 70.);
    let height = field(w, row, "Body height", "10.16", 70.);
    {
        let v = view.clone();
        look::button(w, row, "Draw body", move |w| {
            let (a, b) = (look::field_text(w, width), look::field_text(w, height));
            change(w, &v, |draft| {
                draft.draw_body(&a, &b)?;
                Ok(format!(
                    "Body drawn {} × {} mm; it holds {} pin(s) on each of its left and right \
                     sides and {} on its top and bottom.",
                    nm_to_mm(draft.body[0]),
                    nm_to_mm(draft.body[1]),
                    ComponentDraft::capacity(draft.body, PinSide::Left),
                    ComponentDraft::capacity(draft.body, PinSide::Top)
                ))
            });
        });
    }

    // Number the pins.
    let row = look::wrap_row(w, section);
    let pin_number = field(w, row, "Symbol pin number", "1", 60.);
    let pin_name = field(w, row, "Symbol pin name", "VIN", 90.);
    let pin_kind = field(w, row, "Symbol pin type", "passive", 90.);
    let pin_side = field(w, row, "Symbol pin side", "left", 70.);
    {
        let v = view.clone();
        look::button(w, row, "Add pin", move |w| {
            let texts = [pin_number, pin_name, pin_kind, pin_side].map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                draft.add_pin(&texts[0], &texts[1], &texts[2], &texts[3])?;
                let pin = draft.pins.last().ok_or("no pin was added")?;
                Ok(format!(
                    "Pin {} {} ({}) drawn on the {} side; it connects at {} in the symbol.",
                    pin.number,
                    pin.name,
                    pin.electrical.name(),
                    pin.side.name(),
                    point(pin.connection(draft.body))
                ))
            });
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove pin", move |w| {
            let number = look::field_text(w, pin_number);
            change(w, &v, |draft| {
                draft.remove_pin(&number)?;
                Ok(format!("Pin {number} removed from the symbol."))
            });
        });
    }

    // Sketch pads.
    let row = look::wrap_row(w, section);
    let pad_number = field(w, row, "Pad number", "1", 50.);
    let pad_kind = field(w, row, "Pad kind", "thru_hole", 80.);
    let pad_shape = field(w, row, "Pad shape", "rect", 70.);
    let pad_x = field(w, row, "Pad X", "0", 50.);
    let pad_y = field(w, row, "Pad Y", "0", 50.);
    let pad_w = field(w, row, "Pad width", "1.8", 50.);
    let pad_h = field(w, row, "Pad height", "1.8", 50.);
    let pad_drill = field(w, row, "Pad drill", "1", 50.);
    let corners = field(w, row, "Roundrect corner ratio", "0.25", 72.);
    {
        let v = view.clone();
        look::button(w, row, "Add pad", move |w| {
            let t = [
                pad_number, pad_kind, pad_shape, pad_x, pad_y, pad_w, pad_h, pad_drill, corners,
            ]
            .map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                draft.add_pad_with_ratio(&t[0], &t[1], &t[2], &t[3], &t[4], &t[5], &t[6], &t[7], &t[8])?;
                let pad = draft.pads.last().ok_or("no pad was added")?;
                let corner = if matches!(pad.shape, lince_ecad::kicad::footprint::PadShape::RoundRect { .. }) {
                    format!(", corner radius {} mm", nm_to_mm(pad.shape.corner_radius(pad.size)?))
                } else {
                    String::new()
                };
                Ok(format!(
                    "Pad {} sketched: {} {} at {}, {} × {} mm{}{corner}.",
                    pad.number,
                    pad.kind.name(),
                    pad.shape.name(),
                    point(pad.at),
                    nm_to_mm(pad.size[0]),
                    nm_to_mm(pad.size[1]),
                    pad.drill
                        .map(|d| format!(", drill {} mm", nm_to_mm(d)))
                        .unwrap_or_default()
                ))
            });
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove pad", move |w| {
            let number = look::field_text(w, pad_number);
            change(w, &v, |draft| {
                draft.remove_pad(&number)?;
                Ok(format!("Pad {number} removed from the package."))
            });
        });
    }

    {
        let v = view.clone();
        look::button(w, row, "Pads at leads", move |w| {
            let [kind, shape, width, height, drill, ratio] = [pad_kind, pad_shape, pad_w, pad_h, pad_drill, corners]
                .map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                if kind.trim() != "thru_hole" {
                    return Err("Choose thru_hole to fit the measured leads.".into());
                }
                draft.pads_at_leads_with_ratio(&shape, &width, &height, &drill, &ratio)?;
                Ok(format!(
                    "Sketched {} through-hole pads at the measured leads. Check the body outline before accepting.",
                    draft.pads.len()
                ))
            });
        });
    }

    // Measure the leads of a leaded part, which needs no footprint, and show every binding.
    behavior::bindings_controls(w, section, view);

    // Start with a measured outline.
    let row = look::wrap_row(w, section);
    let outline_w = field(w, row, "Outline width", "2.54", 60.);
    let outline_h = field(w, row, "Outline height", "7.62", 60.);
    let outline_x = field(w, row, "Outline X", "0", 50.);
    let outline_y = field(w, row, "Outline Y", "2.54", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Measured outline", move |w| {
            let t = [outline_w, outline_h, outline_x, outline_y].map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                draft.measure_outline(&t[0], &t[1], &t[2], &t[3])?;
                Ok(format!(
                    "Measured outline recorded: {} × {} mm centred at {} from the footprint \
                     anchor, written on the fabrication layer.",
                    t[0], t[1],
                    draft.outline.map(|o| point(o.centre)).unwrap_or_default()
                ))
            });
        });
    }

    // Enter package limits.
    let row = look::wrap_row(w, section);
    let limits = LimitKind::ALL.map(|kind| {
        let name = match kind {
            LimitKind::Power => "Power limit",
            LimitKind::Voltage => "Voltage limit",
            LimitKind::Current => "Current limit",
            LimitKind::Temperature => "Temperature limit",
        };
        (kind, field(w, row, name, "", 80.))
    });
    {
        let v = view.clone();
        look::button(w, row, "Enter limits", move |w| {
            let typed: Vec<(LimitKind, String)> = limits
                .iter()
                .map(|(kind, f)| (*kind, look::field_text(w, *f)))
                .filter(|(_, text)| !text.is_empty())
                .collect();
            change(w, &v, |draft| {
                if typed.is_empty() {
                    return Err("type at least one limit with its unit, such as 250 mW".to_owned());
                }
                for (kind, text) in &typed {
                    draft.set_limit(*kind, text)?;
                }
                Ok(format!(
                    "Package limits: {}.",
                    draft
                        .limits
                        .iter()
                        .map(|l| format!("{} {}", l.kind.name(), l.text))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            });
        });
    }

    // Map terminals visually.
    let row = look::wrap_row(w, section);
    let map_pin = field(w, row, "Map pin", "1", 60.);
    let map_pad = field(w, row, "Map pad", "1", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Map terminal", move |w| {
            let (pin, pad) = (look::field_text(w, map_pin), look::field_text(w, map_pad));
            change(w, &v, |draft| draft.map(&pin, &pad));
        });
    }

    // Beyond one pin on one pad: a split symbol, a further pad of one function, a configurable
    // pin and a contact left open by design.
    let row = look::wrap_row(w, section);
    let unit_pin = field(w, row, "Unit pin", "1", 50.);
    let unit = field(w, row, "Pin unit", "2", 40.);
    {
        let v = view.clone();
        look::button(w, row, "Set unit", move |w| {
            let (pin, unit) = (look::field_text(w, unit_pin), look::field_text(w, unit));
            change(w, &v, |draft| draft.set_unit(&pin, &unit));
        });
    }
    let join_pad = field(w, row, "Join pad", "EP", 50.);
    let join_pin = field(w, row, "Onto pin", "1", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Join pad", move |w| {
            let (pad, pin) = (look::field_text(w, join_pad), look::field_text(w, join_pin));
            change(w, &v, |draft| draft.join(&pad, &pin));
        });
    }
    let row = look::wrap_row(w, section);
    let alternate_pin = field(w, row, "Alternate pin", "1", 50.);
    let alternate_name = field(w, row, "Alternate name", "SDA", 80.);
    let alternate_kind = field(w, row, "Alternate type", "bidirectional", 90.);
    {
        let v = view.clone();
        look::button(w, row, "Add alternate", move |w| {
            let typed = [alternate_pin, alternate_name, alternate_kind].map(|f| look::field_text(w, f));
            change(w, &v, |draft| draft.add_alternate(&typed[0], &typed[1], &typed[2]));
        });
    }
    let unused_pad = field(w, row, "Unused pad", "4", 50.);
    for (label, unused) in [("Leave pad unused", true), ("Clear unused", false)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let pad = look::field_text(w, unused_pad);
            change(w, &v, |draft| draft.mark_unused(&pad, unused));
        });
    }
    let row = look::wrap_row(w, section);
    let chosen = field(w, row, "Terminal number", "1", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Select terminal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let number = look::field_text(w, chosen).trim().to_owned();
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return v.say(w, "Press New component first: there is no terminal to select.");
            };
            let Some(terminal) = draft.terminal(&number) else {
                return v.say(
                    w,
                    format!("Nothing selected: {} has no pin or pad {number}.", draft.name),
                );
            };
            *shared.work.library.terminal.borrow_mut() = Some(number);
            match placed_pin(&shared, &draft, &terminal) {
                Some((object, at)) => {
                    shared.select(w, Some(object));
                    v.say(
                        w,
                        format!(
                            "Selected {}; it is sheet pin {at} of the project, so the sheet and \
                             the board show it too.",
                            terminal.line()
                        ),
                    );
                }
                None => {
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Selected {}; the part is on no sheet yet, so the two drawings here \
                             show it.",
                            terminal.line()
                        ),
                    );
                }
            }
        });
    }

    // Offer a linked solid once 04 has made one.
    let row = look::wrap_row(w, section);
    let solid = field(w, row, "Solid file", "", 220.);
    {
        let v = view.clone();
        look::button(w, row, "Link solid", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let path = look::field_text(w, solid);
            let carried = solids(&shared);
            change(w, &v, |draft| {
                let linkable: Vec<&str> = carried
                    .iter()
                    .filter(|(_, said)| said.is_ok())
                    .map(|(p, _)| p.as_str())
                    .collect();
                match carried.iter().find(|(p, _)| *p == path) {
                    Some((_, Err(why))) => return Err(format!("{path} cannot be linked yet: {why}")),
                    Some((_, Ok(_))) => {}
                    None if linkable.is_empty() => {
                        return Err(
                            "this project carries no solid yet: add a part with New part (04), \
                             and until then the measured outline stands for the body"
                                .to_owned(),
                        );
                    }
                    None => {
                        return Err(format!(
                            "{path:?} is not a solid of this project; link one of {}",
                            linkable.join(", ")
                        ));
                    }
                }
                Ok(match draft.link_solid(&path)? {
                    SolidKind::Step => format!(
                        "{path} linked as the package body; the footprint names it as its 3D \
                         model."
                    ),
                    SolidKind::Part => format!(
                        "{path} linked as the package body; the symbol names it as \
                         {SOLID_PROPERTY}. KiCad cannot read a feature history, so the footprint \
                         names no 3D model and KiCad shows the measured outline until {}.",
                        step_export(&path)
                    ),
                })
            });
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Solid offer", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let linked = shared
                .work
                .library
                .component
                .borrow()
                .as_ref()
                .and_then(|d| d.solid.clone());
            let carried = solids(&shared);
            let line = |(path, said): &(String, Result<(SolidKind, String), String>)| match said {
                Ok((_, what)) => format!("{path} ({what})"),
                Err(why) => format!("{path} ({why})"),
            };
            let (ready, waiting): (Vec<_>, Vec<_>) =
                carried.iter().partition(|(_, said)| said.is_ok());
            let mut parts = Vec::new();
            match linked {
                Some(path) if solid_kind(&path) == Some(SolidKind::Part) => parts.push(format!(
                    "linked: {path}, named on the symbol; KiCad shows the measured outline until {}",
                    step_export(&path)
                )),
                Some(path) => parts.push(format!("linked: {path}")),
                None if carried.is_empty() => parts.push(
                    "no solid in this project yet: the measured outline stands for the body \
                     until a part from 04 is added"
                        .to_owned(),
                ),
                None => {}
            }
            if !ready.is_empty() {
                parts.push(format!(
                    "solids to link: {}",
                    ready.into_iter().map(line).collect::<Vec<_>>().join(", ")
                ));
            }
            if !waiting.is_empty() {
                parts.push(format!(
                    "not linkable yet: {}",
                    waiting.into_iter().map(line).collect::<Vec<_>>().join(", ")
                ));
            }
            Arc::from(parts.join(" · "))
        });
    }

    // Align the linked body on the land pattern, then reserve room to place and remove the part.
    let row = look::wrap_row(w, section);
    let body_x = field(w, row, "Body X", "0", 50.);
    let body_y = field(w, row, "Body Y", "0", 50.);
    let body_z = field(w, row, "Body Z", "0", 50.);
    let body_turn = field(w, row, "Body turn", "0", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Align body", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let t = [body_x, body_y, body_z, body_turn].map(|f| look::field_text(w, f));
            let linked = shared
                .work
                .library
                .component
                .borrow()
                .as_ref()
                .and_then(|d| d.solid.clone());
            let extent = linked.as_deref().map(|path| body_extent(&shared, path));
            change(w, &v, |draft| {
                let extent = match extent {
                    Some(Err(why)) => return Err(why),
                    Some(Ok(extent)) => extent,
                    None => None,
                };
                let pose = draft.align_body(extent, &t[0], &t[1], &t[2], &t[3])?;
                let placed = format!(
                    "Body aligned: turned {}° at ({}, {}) mm, {} mm above the board.",
                    pose.degrees(),
                    nm_to_mm(pose.offset[0]),
                    nm_to_mm(pose.offset[1]),
                    nm_to_mm(pose.offset[2])
                );
                let off: Vec<String> = draft
                    .findings()
                    .into_iter()
                    .filter(|f| f.contains("aligned body"))
                    .collect();
                Ok(match (pose.footprint(), off.first()) {
                    (_, Some(first)) => format!(
                        "{placed} It does not sit on the measured outline yet: {first}{}.",
                        if off.len() > 1 {
                            format!(" (and {} more)", off.len() - 1)
                        } else {
                            String::new()
                        }
                    ),
                    (Some(_), None) => format!(
                        "{placed} It sits on the measured outline within {} mm.",
                        nm_to_mm(ALIGN_TOLERANCE)
                    ),
                    (None, None) => format!(
                        "{placed} Lince does not measure a STEP file, so the pose is as entered; \
                         KiCad's 3D view shows it on the footprint."
                    ),
                })
            });
        });
    }
    let row = look::wrap_row(w, section);
    let clearance = field(w, row, "Assembly clearance", "0.25", 60.);
    let removal = field(w, row, "Removal height", "", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Reserve space", move |w| {
            let t = [clearance, removal].map(|f| look::field_text(w, f));
            change(w, &v, |draft| {
                let reserve = draft.reserve_space(&t[0], &t[1])?;
                let courtyard = draft
                    .courtyard()
                    .map(|[a, b]| format!(" The courtyard runs from {} to {}.", point(a), point(b)))
                    .unwrap_or_default();
                let short = draft
                    .findings()
                    .into_iter()
                    .find(|f| f.contains("kept free above"))
                    .map(|f| format!(" But {f}."))
                    .unwrap_or_default();
                Ok(format!(
                    "Reserved {} mm around the part and {} mm above the board to fit and remove \
                     it.{courtyard}{short}",
                    nm_to_mm(reserve.clearance),
                    nm_to_mm(reserve.removal)
                ))
            });
        });
    }
    {
        let v = view.clone();
        look::button(w, open_row, "New component", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, name);
            let reference = look::field_text(w, prefix);
            match ComponentDraft::new(&typed, &reference) {
                Ok(draft) => {
                    let taken = accepted(&shared, &draft.name);
                    let said = format!(
                        "New component {} opened in the project library: a {} × {} mm body, no \
                         pins, no pads, no outline and no limits yet. Nothing is written until \
                         Accept library edit.{}",
                        draft.name,
                        nm_to_mm(draft.body[0]),
                        nm_to_mm(draft.body[1]),
                        if taken {
                            " The library already holds a part of this name, so accepting it \
                             would be refused; choose another name to add a second part."
                        } else {
                            ""
                        }
                    );
                    *shared.work.library.component.borrow_mut() = Some(draft);
                    shared.work.library.previewed.borrow_mut().take();
                    shared.work.library.model.borrow_mut().take();
                    shared.work.library.composer.take();
                    shared.work.library.refused.borrow_mut().take();
                    shared.work.library.terminal.borrow_mut().take();
                    for &(field, initial) in &defaults {
                        w.set_field_text(field, initial);
                    }
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(why) => v.say(w, format!("No component was opened: {why}")),
            }
        });
    }

    {
        let v = view.clone();
        look::status(w, section, "Land pattern", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let draft = shared.work.library.component.borrow();
            Arc::from(match draft.as_ref() {
                Some(draft) => draft.dimensions(),
                None => "no draft · press New component to start one".to_owned(),
            })
        });
    }

    // Preview use in a new sheet, then accept the library edit.
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Preview in new sheet", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return v.say(w, "Press New component first: there is nothing to preview.");
            };
            match draft.preview(&shared.project.0) {
                Ok(preview) => {
                    let said = format!(
                        "{} placed as {} on a new sheet and read back: {}. {} Nothing was \
                         written to the project.",
                        preview.reference,
                        preview.lib_id,
                        preview_pins(&preview),
                        if preview.shorted.is_empty() {
                            "No two pins touch.".to_owned()
                        } else {
                            format!("Pins joined with no wire: {:?}.", preview.shorted)
                        }
                    );
                    *shared.work.library.previewed.borrow_mut() = Some((draft, preview));
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(why) => v.say(w, format!("The symbol does not place on a sheet: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Accept library edit", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return v.say(w, "Press New component first: there is nothing to accept.");
            };
            let previewed = shared
                .work
                .library
                .previewed
                .borrow()
                .as_ref()
                .is_some_and(|(seen, preview)| *seen == draft && preview.shorted.is_empty());
            if !previewed {
                return v.say(
                    w,
                    format!(
                        "Not accepted: press Preview in new sheet first. {} has changed since its \
                         last preview, was never previewed or joined two pins there, and a \
                         library edit is accepted only after its use on a new sheet has been \
                         seen.",
                        draft.name
                    ),
                );
            }
            if let Some(link) = &draft.model
                && shared.session.borrow().bytes_of(&link.file).is_none()
            {
                return v.say(
                    w,
                    format!(
                        "Not accepted: {} selects the model {}, which is not published yet. \
                         Press Publish revision first, so the library never names a model the \
                         project does not hold.",
                        draft.name, link.file
                    ),
                );
            }
            let files = match library_files(&shared) {
                Ok(files) => files,
                Err(why) => return v.say(w, format!("Not accepted: {why}")),
            };
            let edits = match draft.edits(&files, &mut Identities::fresh()) {
                Ok(edits) => edits,
                Err(why) => return v.say(w, format!("Not accepted: {why}")),
            };
            super::apply_edit(
                w,
                &v,
                &shared,
                &format!("Accept library edit {}", draft.name),
                Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
            );
        });
    }

    // What the model says, as text and as two drawings.
    {
        let v = view.clone();
        look::status(w, section, "Component draft", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let library = &shared.work.library;
            let Some(draft) = library.component.borrow().clone() else {
                return Arc::from("no component open · press New component to draw one");
            };
            let findings = draft.findings();
            let previewed = library
                .previewed
                .borrow()
                .as_ref()
                .is_some_and(|(seen, _)| *seen == draft);
            Arc::from(format!(
                "{} · body {} × {} mm · {} pin(s) · {} pad(s) · {} · limits: {} · {} · {}",
                draft.name,
                nm_to_mm(draft.body[0]),
                nm_to_mm(draft.body[1]),
                draft.pins.len(),
                draft.pads.len(),
                match &draft.outline {
                    Some(o) => format!(
                        "outline {} × {} mm measured",
                        nm_to_mm(o.size[0]),
                        nm_to_mm(o.size[1])
                    ),
                    None => "outline not measured".to_owned(),
                },
                if draft.limits.is_empty() {
                    "none".to_owned()
                } else {
                    draft
                        .limits
                        .iter()
                        .map(|l| format!("{} {}", l.kind.name(), l.text))
                        .collect::<Vec<_>>()
                        .join(", ")
                },
                if findings.is_empty() {
                    "0 findings".to_owned()
                } else {
                    format!("{} finding(s): {}", findings.len(), findings.join("; "))
                },
                if accepted(&shared, &draft.name) {
                    "accepted into the project library"
                } else if previewed {
                    "previewed in a new sheet, not yet accepted"
                } else {
                    "not previewed since its last change"
                }
            ))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Pin and pad map", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return Arc::from("no component open");
            };
            let map = draft.terminal_map();
            let mut parts: Vec<String> = map
                .links
                .iter()
                .map(|l| format!("pin {} {} → pad {}", l.pin, l.name, l.pad))
                .collect();
            if !map.open_pins.is_empty() {
                parts.push(format!("pins on no pad: {}", map.open_pins.join(", ")));
            }
            if !map.open_pads.is_empty() {
                parts.push(format!("pads with no pin: {}", map.open_pads.join(", ")));
            }
            if parts.is_empty() {
                parts.push("no pins and no pads yet".to_owned());
            }
            Arc::from(parts.join(" · "))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Terminals", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return Arc::from("no component open");
            };
            let terminals = draft.terminals();
            Arc::from(if terminals.is_empty() {
                "no terminals yet".to_owned()
            } else {
                terminals
                    .iter()
                    .map(DraftTerminal::line)
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Selected terminal", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(draft) = shared.work.library.component.borrow().clone() else {
                return Arc::from("no component open");
            };
            Arc::from(match shown_terminal(&shared, &draft) {
                Some(terminal) => terminal.line(),
                None => "none · type a pin or pad number and press Select terminal".to_owned(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Sheet preview", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let library = &shared.work.library;
            let current = library.component.borrow().clone();
            let previewed = library.previewed.borrow();
            Arc::from(match previewed.as_ref() {
                None => "not previewed".to_owned(),
                Some((seen, preview)) => format!(
                    "{} as {} at {} · {}{}",
                    preview.reference,
                    preview.lib_id,
                    point(preview.at),
                    preview_pins(preview),
                    if current.as_ref() == Some(seen) {
                        ""
                    } else {
                        " · the draft changed since this preview"
                    }
                ),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Project library", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let mut listed = library_contents(&kicad_files(&shared));
            // Stable display order per file, independent of the creation order
            // of symbols inside a KiCad library.
            listed.sort();
            Arc::from(if listed.is_empty() {
                "empty: no symbol or footprint yet".to_owned()
            } else {
                listed
                    .into_iter()
                    .map(|(file, what)| format!("{file}: {what}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Library parts", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(parts_text(&kicad_files(&shared)))
        });
    }
    drawings(w, section, view);
}

/// Every previewed pin: its number and name, where the sheet anchors it, and its pad.
fn preview_pins(preview: &SheetPreview) -> String {
    preview
        .pins
        .iter()
        .map(|p| {
            format!(
                "pin {} {} at {} → {}",
                p.number,
                p.name,
                point(p.anchor),
                p.pad
                    .as_ref()
                    .map_or_else(|| "no pad".to_owned(), |pad| format!("pad {pad}"))
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The component drawing and the sheet preview drawing, redrawn whenever the session moves.
fn drawings(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let drawing = w.image_canvas(draw::DRAWING);
    let sheet = w.image_canvas(draw::SHEET);
    let row = look::wrap_row(w, section);
    for (key, size, alt) in [
        (drawing, draw::DRAWING, "Component drawing"),
        (sheet, draw::SHEET, "Sheet preview drawing"),
    ] {
        let n = w.image(
            row,
            LayoutStyle::default().fixed(size[0] as f32, size[1] as f32),
            Visual::NONE,
            key,
            ImageFit::Fill,
        );
        w.semantics(
            n,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Image,
                name: Some(alt.into()),
                ..Default::default()
            },
        );
    }
    let v = view.clone();
    w.effect(move |w| {
        let (draft, preview, chosen) = match v.shared(w) {
            Some(shared) => {
                let _ = w.get(shared.turn);
                let library = &shared.work.library;
                let draft = library.component.borrow().clone();
                let preview = library.previewed.borrow().as_ref().map(|(_, p)| p.clone());
                let chosen = draft.as_ref().and_then(|d| shown_terminal(&shared, d));
                (draft, preview, chosen)
            }
            None => (None, None, None),
        };
        w.set_image_pixels(
            drawing,
            draw::DRAWING,
            draw::component(draft.as_ref(), chosen.as_ref()),
        );
        w.set_image_pixels(
            sheet,
            draw::SHEET,
            draw::sheet(preview.as_ref(), chosen.as_ref()),
        );
    });
}

/// `Behavior`, `Save draft` and `Publish revision` for the component being drawn: a real
/// `ailuros.behavior/1` model written and checked by [`behavior`], linked to this variant through
/// the variant's own terminal map, and published as `experiments/<id>.json`.
fn behavior_controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let family_field = field(w, row, "Component family", "Linear potentiometer", 150.);
    let value_field = field(w, row, "Model value", "10 kΩ", 90.);
    let terminals_field = field(w, row, "Terminal map", "1=VIN,2=SENSE,3=RET", 170.);
    let evaluator_field = field(
        w,
        row,
        "Evaluator",
        lince_mixed_signal::behavior::EVALUATORS[0],
        170.,
    );
    let tools = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, tools, "Behavior", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let library = &shared.work.library;
            let Some(draft) = library.component.borrow().clone() else {
                return v.say(
                    w,
                    "Press New component first: a behavior belongs to a component.",
                );
            };
            let family = look::field_text(w, family_field);
            let value = look::field_text(w, value_field);
            let evaluator = look::field_text(w, evaluator_field);
            let map = look::field_text(w, terminals_field);
            let authored = behavior::Family::parse(&family)
                .and_then(|family| behavior::author(family, &value, &evaluator))
                .and_then(|authored| {
                    let link = behavior::link(&authored, &draft, &map)?;
                    Ok((authored, link))
                });
            match authored {
                Ok((authored, link)) => {
                    let said = format!(
                        "{} · {} selects it through its terminal map {}. Nothing is published \
                         until Publish revision.",
                        behavior::describe(&authored),
                        draft.name,
                        link.map_text()
                    );
                    if let Some(open) = library.component.borrow_mut().as_mut() {
                        behavior::initial_value(open, &authored);
                        open.link_model(Some(link));
                    }
                    library.composer.take();
                    *library.model.borrow_mut() = Some(authored);
                    library.refused.borrow_mut().take();
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(why) => {
                    // Refused by name; the previous model and the draft's link stay as they were.
                    let why = format!(
                        "Refused: {why}. The previous model revision and the component's link are \
                         kept; an unavailable model is never read as zero resistance, zero load \
                         or a passed check."
                    );
                    *library.refused.borrow_mut() = Some(why.clone());
                    shared.changed(w);
                    v.say(w, why);
                }
            }
        });
    }
    behavior::composer::save_controls(w, tools, view, terminals_field);
    {
        let v = view.clone();
        look::button(w, tools, "Publish revision", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let library = &shared.work.library;
            if let Some(why) = library.refused.borrow().clone() {
                return v.say(
                    w,
                    format!("Nothing is published while a model is refused. {why}"),
                );
            }
            let Some(authored) = library.model.borrow().clone() else {
                return v.say(
                    w,
                    "A published revision needs a behavior. Press New component, then Behavior.",
                );
            };
            if let Err(why) = behavior::composer::publishable(library, &authored) {
                return v.say(w, why);
            }
            let present = shared
                .session
                .borrow()
                .bytes_of(&authored.file)
                .map(<[u8]>::to_vec);
            match present {
                Some(bytes) if bytes == authored.bytes => v.say(
                    w,
                    format!(
                        "{} is already published, byte for byte: this variant selects the same \
                         model revision {}.",
                        authored.file, authored.definition.revision
                    ),
                ),
                Some(_) => v.say(
                    w,
                    format!(
                        "Not published: {} already holds a different model under the same \
                         identity. A published revision is never rewritten in place.",
                        authored.file
                    ),
                ),
                None => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Publish {} revision {}",
                        authored.definition.id, authored.definition.revision
                    ),
                    Edit::Source {
                        path: authored.file.clone(),
                        bytes: authored.bytes.clone(),
                    },
                ),
            }
        });
    }
    let v = view.clone();
    look::status(w, section, "Library model", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let library = &shared.work.library;
        if let Some(why) = library.refused.borrow().clone() {
            return Arc::from(why);
        }
        let draft = library.component.borrow().clone();
        let model = library.model.borrow().clone();
        Arc::from(match (draft, model) {
            (Some(draft), Some(model)) => {
                let published = shared
                    .session
                    .borrow()
                    .bytes_of(&model.file)
                    .is_some_and(|bytes| bytes == model.bytes.as_slice());
                format!(
                    "{} · {} · {} · {}",
                    draft.name,
                    behavior::description(&model, false),
                    match &draft.model {
                        Some(link) => format!("terminal map {}", link.map_text()),
                        None => "not linked".to_owned(),
                    },
                    if published {
                        format!("published as {}", model.file)
                    } else {
                        "not yet published".to_owned()
                    }
                )
            }
            (Some(draft), None) => format!("{} · no behavior yet · press Behavior", draft.name),
            (None, _) => "no draft · press New component to start one".to_owned(),
        })
    });
    behavior::composer::show(w, section, view, terminals_field, evaluator_field);
    behavior::inspection_controls(w, section, view);
    behavior::refresh::controls(w, section, view);
    behavior::starting_controls(w, section, view);
    behavior::origin_controls(w, section, view, [family_field, value_field, evaluator_field]);
    behavior::import_controls(w, section, view, terminals_field, evaluator_field);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Session;
    use lince_world::cad::edit as part_edit;

    #[test]
    fn the_board_pattern_uses_the_measured_leads_and_refuses_a_partial_fit() {
        let mut draft = ComponentDraft::new("Storage", "C").unwrap();
        draft.draw_body("5.08", "7.62").unwrap();
        draft.add_pin("1", "+", "passive", "left").unwrap();
        draft.add_pin("2", "-", "passive", "right").unwrap();
        draft.add_lead("1", "0", "0", "0.5").unwrap();
        draft.add_lead("2", "2.54", "0", "0.8").unwrap();
        assert!(draft.pads_at_leads("circle", "1.8", "1.8", "0.8").is_err());
        assert!(draft.pads.is_empty());
        draft.pads_at_leads("circle", "1.8", "1.8", "1").unwrap();
        assert_eq!(draft.pads.len(), 2);
        assert_eq!(draft.pads[1].at, [2_540_000, 0]);
        assert_eq!(draft.pads[1].drill, Some(1_000_000));
        assert!(draft.pads_at_leads("circle", "2", "2", "1.2").is_err());
        assert_eq!(draft.pads[1].drill, Some(1_000_000));
        draft.measure_outline("5.08", "2.54", "1.27", "0").unwrap();
        assert!(draft.findings().is_empty(), "{:?}", draft.findings());
    }

    /// `local_part` in the editor: the Divider package reopened from its archive alone lists J1
    /// with its square first pad and two round pads, sizes and drills, and R_Test with its
    /// surface lands. A pad then added to J1 with no pin is the finding the editor shows, with
    /// the pad's line, in place of the part.
    #[test]
    fn the_library_lists_each_parts_pads_and_drills_and_its_open_contacts() {
        let archive = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(archive)).expect("opens");
        let session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let mut files: BTreeMap<String, Vec<u8>> = session
            .sources()
            .iter()
            .filter_map(|(path, staged)| {
                path.strip_prefix(ELECTRONICS)
                    .map(|name| (name.to_owned(), staged.bytes.clone()))
            })
            .collect();
        assert_eq!(
            parts_text(&files),
            "J1_Test: pin 1 → pad 1: rect 1.8 × 1.8 mm, drill 1 mm; \
             pin 2 → pad 2: circle 1.8 mm, drill 1 mm; \
             pin 3 → pad 3: circle 1.8 mm, drill 1 mm · \
             R_Test: pin 1 → pad 1: rect 1.2 × 1.2 mm, surface land; \
             pin 2 → pad 2: rect 1.2 × 1.2 mm, surface land"
        );

        let footprint = "Ailuros.pretty/J1_Test.kicad_mod";
        let mut text = String::from_utf8(files[footprint].clone()).expect("UTF-8");
        let close = text.trim_end().rfind(')').expect("the footprint closes");
        text.insert_str(
            close,
            "\n  (pad \"4\" thru_hole circle (at 0 7.62) (size 1.8 1.8) (drill 1) (layers \"*.Cu\" \"*.Mask\"))",
        );
        let line = text
            .lines()
            .position(|l| l.contains("(pad \"4\""))
            .expect("pad 4 is written")
            + 1;
        files.insert(footprint.to_owned(), text.into_bytes());
        let shown = parts_text(&files);
        assert!(
            shown.starts_with(&format!(
                "J1_Test cannot be placed on a board: pad 4 at line {line} column 3 of {footprint} \
                 has no symbol pin · R_Test: "
            )),
            "{shown}"
        );
    }

    /// `Link solid` offers a 04 part whose features build a body, refuses one still in progress by
    /// name, offers a STEP file as it is, and passes over a `mechanical/` file that is no part.
    #[test]
    fn link_solid_offers_the_projects_04_parts() {
        let plate = features::plate(20., 10., 3., 2.).expect("a plate");
        let offered = offer("mechanical/carrier.json", &plate.to_json());
        assert_eq!(
            offered,
            Some(Ok((SolidKind::Part, "04 part, 20 × 10 × 3 mm".to_owned())))
        );

        let unbuilt = part_edit::new_part("lid").expect("a new part");
        let Some(Err(why)) = offer("mechanical/lid.json", &unbuilt.to_json()) else {
            panic!("a part with no body is not offered");
        };
        assert!(why.contains("no body"), "{why}");

        assert_eq!(
            offer("mechanical/case.step", b"ISO-10303-21;"),
            Some(Ok((SolidKind::Step, "STEP".to_owned())))
        );
        assert_eq!(offer("mechanical/opening.json", b"{\"openings\": []}"), None);
        assert_eq!(offer("mechanical/../carrier.json", &plate.to_json()), None);
        assert_eq!(offer("electronics/carrier.json", &plate.to_json()), None);

        // A linked part is named on the symbol and never written as KiCad's 3D model.
        let mut draft = ComponentDraft::new("J1_Test", "J").expect("a draft");
        assert_eq!(
            draft.link_solid("mechanical/carrier.json"),
            Ok(SolidKind::Part)
        );
        assert!(
            draft
                .symbol_draft()
                .properties
                .iter()
                .any(|p| p.key == SOLID_PROPERTY && p.value == "mechanical/carrier.json" && p.hidden)
        );
        assert!(!draft.footprint_text().contains("(model"));
        assert_eq!(draft.link_solid("mechanical/case.step"), Ok(SolidKind::Step));
        assert!(
            draft
                .footprint_text()
                .contains("(model \"${KIPRJMOD}/../mechanical/case.step\"")
        );
    }

    /// `Align body` with a 04 part: the plate is measured from its own rebuilt features, centred
    /// as 04 extrudes a sketch, and turned a quarter it covers J1's measured outline exactly; a
    /// part that is not one is refused by name. The edges are worked out by hand: a 7.62 × 2.54 mm
    /// plate turned 90° and moved to (0, 2.54) covers x ±1.27 and y -1.27 to 6.35 mm.
    #[test]
    fn align_body_measures_the_04_part_and_lays_it_on_the_measured_outline() {
        let plate = features::plate(7.62, 2.54, 8.5, 1.).expect("a plate");
        let extent = measured("mechanical/j1-body.json", &plate.to_json()).expect("it rebuilds");
        assert_eq!(
            extent,
            [
                [-3_810_000, 3_810_000],
                [-1_270_000, 1_270_000],
                [0, 8_500_000]
            ]
        );
        let unbuilt = part_edit::new_part("lid").expect("a new part");
        let why = measured("mechanical/lid.json", &unbuilt.to_json()).expect_err("no body");
        assert!(why.contains("no body yet"), "{why}");
        assert!(measured("mechanical/x.json", b"{}").is_err());

        let mut draft = ComponentDraft::new("J1_Test", "J").expect("a draft");
        draft.draw_body("5.08", "10.16").expect("a body");
        for (n, name, y) in [("1", "VIN", "0"), ("2", "SENSE", "2.54"), ("3", "RET", "5.08")] {
            draft.add_pin(n, name, "passive", "left").expect("a pin");
            draft
                .add_pad(n, "thru_hole", "circle", "0", y, "1.8", "1.8", "1")
                .expect("a pad");
        }
        draft.measure_outline("2.54", "7.62", "0", "2.54").expect("measured");
        draft.link_solid("mechanical/j1-body.json").expect("a 04 part");
        draft
            .align_body(Some(extent), "0", "2.54", "0", "90")
            .expect("a pose");
        assert_eq!(draft.findings(), Vec::<String>::new());
        draft.reserve_space("0.25", "12").expect("a reserve");
        assert!(
            draft.dimensions().ends_with(
                "body mechanical/j1-body.json turned 90° over (-1.27, -1.27)–(1.27, 6.35) mm, 0 \
                 to 8.5 mm above the board · courtyard (-1.52, -1.52)–(1.52, 6.6) mm with 0.25 \
                 mm clearance, 12 mm kept free above"
            ),
            "{}",
            draft.dimensions()
        );
        // The picture draws the body and the courtyard without failing on either.
        assert!(!draw::component(Some(&draft), None).is_empty());
    }
}
