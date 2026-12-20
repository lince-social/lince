//! The `Parts` group: search the project's personal, project and supplier libraries, pick a part
//! by dragging it onto a hole or by keyboard, pose it, preview every lead on the Protoboard view,
//! and insert it (Workbench, the third "Start with a blank bench" checkbox).
//!
//! Controls: the fields `Search family`, `Search value`, `Search package` and `Search
//! simulation` with `Search libraries`; one `Part …` button per result; the field `First hole`;
//! `Rotate`, `Flip`, `Insert part` and `Cancel placement`; the field `Sheet reference` with `Seat
//! sheet part`. Labels: `Library search`, `Part inspection`, `Placement preview`, `Placement
//! status`, `Terminal leads` and `Strip and net`.
//!
//! - **Pick by drag or by keyboard.** Pressing a result stages it; dragging it onto a hole stages
//!   it with that hole first and previews it while it moves. By keyboard: focus a result and
//!   press Enter, then type the hole into `First hole` and press Enter, or press a hole of the
//!   Protoboard view.
//! - **Nothing is written before `Insert part`.** Every lead is drawn on its hole as it would sit:
//!   pin 1 with a square mark, a blocked or incompatible hole marked and named. A blocked or
//!   incompatible pose refuses `Insert part` with the reason for each lead.
//! - **A part the sheet already draws is seated, not inserted.** Type its reference into `Sheet
//!   reference` and press Enter to stage it; pose and preview it as above; `Seat sheet part`
//!   writes its leads and port bindings and no symbol ([`seat::seating`]). A reference the sheet
//!   does not hold, or one already seated, is refused by name.
//! - **A ready pose is held on the bench's prototype** ([`guarded`]): the same placement staged
//!   there as `Provisional` (`lince_ailuros_project::bench::stage`), a library part over the sheet
//!   as its insertion would draw it, and `Placement preview` names the holes accepting it fills,
//!   or why that guard would refuse it. `Insert part` and `Seat sheet part` accept it as a
//!   guarded `Seat` that names the occurrence by symbol UUID.
//! - **Escape cancels the entire placement** from any staging control, the holes of the
//!   Protoboard view included, and so does `Cancel placement`: the held placement is cancelled on
//!   the prototype (`Cancel`). A cancelled placement wrote nothing, so there is nothing to undo.
//! - **The selected terminal's leads are boxed.** When the selection is a sheet pin or a board
//!   pad, the holes its leads sit in are drawn boxed and named in `Terminal leads`.
//! - **Its actual strip and intended net are marked apart.** When the selection is a sheet pin,
//!   an occurrence port or a contact a lead is in, the holes joined to its lead and the lead holes
//!   of the rest of its net are drawn with two distinct marks, a lead hole in only one of them as
//!   a disagreement, and all of it said in `Strip and net` ([`super::marks`]).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{self, Command};
use lince_ailuros_project::session::Edit;
use lince_content::held::Held;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::circuit::Projection;

use super::super::power::{self, Side};
use super::libraries::{self, Candidate, Libraries, Query, Source};
use super::seat::{self, Pose, Seat};
use crate::driver::ailuros_project::{Castle, Shared, apply_edit, caption, group, value};

/// A candidate's identity across searches: its library kind, library and name.
type Key = (Source, String, String);

fn key_of(c: &Candidate) -> Key {
    (c.source, c.library.clone(), c.name.clone())
}

/// What the Protoboard view draws over one hole.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    /// A staged lead would sit here, free; `first` for pin 1.
    Lead { first: bool, text: String },
    /// A staged lead would sit here, but another lead holds the hole.
    Blocked(String),
    /// A staged lead cannot sit here.
    Incompatible(String),
    /// A lead of the selected terminal sits here.
    Boxed(String),
    /// On the selected terminal's actual strip: joined to its lead ([`super::marks`]).
    Strip(String),
    /// A lead on the selected terminal's intended net, on its actual strip as well.
    Net(String),
    /// A lead in only one of the two sets: the board and the sheet disagree here.
    Disagrees(String),
    /// On the supply side of the traced round trip (12, Trace supply and return).
    Supply(String),
    /// On the return side of the traced round trip.
    Return(String),
}

impl Mark {
    pub(crate) fn text(&self) -> &str {
        match self {
            Mark::Lead { text, .. }
            | Mark::Blocked(text)
            | Mark::Incompatible(text)
            | Mark::Boxed(text)
            | Mark::Strip(text)
            | Mark::Net(text)
            | Mark::Disagrees(text)
            | Mark::Supply(text)
            | Mark::Return(text) => text,
        }
    }
}

/// The traced round trip over the board ([`power::overlay`]): each hole marked with the side it
/// is on and what the trace says there.
pub(crate) fn power_marks(
    overlay: BTreeMap<String, (Side, String)>,
) -> impl Iterator<Item = (String, Mark)> {
    overlay.into_iter().map(|(hole, (side, text))| {
        let mark = match side {
            Side::Supply => Mark::Supply(text),
            Side::Return => Mark::Return(text),
        };
        (hole, mark)
    })
}

/// What is staged: a library part to insert, or a part the sheet already draws to seat.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Library(Key),
    /// A sheet reference: J1, R1, …
    Sheet(String),
}

impl Pick {
    /// The staged part's name: the library part's, or the sheet reference.
    fn name(&self) -> &str {
        match self {
            Pick::Library(key) => &key.2,
            Pick::Sheet(reference) => reference,
        }
    }
}

/// The placement being staged: which part, its first hole when chosen, and its pose.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stage {
    pick: Pick,
    first: Option<String>,
    quarter_turns: u8,
    flipped: bool,
}

/// What the Parts group shares with the Protoboard view.
#[derive(Clone)]
pub(crate) struct Overlay {
    /// The marks the view draws over its holes, by hole name.
    pub(crate) marks: Signal<Arc<BTreeMap<String, Mark>>>,
    /// The hole controls the view drew last, for a drop to find the hole under it.
    pub(crate) holes: Rc<RefCell<Vec<(NodeIdx, String)>>>,
    /// The placement being staged, if any.
    stage: Signal<Option<Stage>>,
    /// The same placement held on the bench's prototype ([`guarded`]), and the projection it
    /// is held over: what Escape cancels there.
    held: Rc<RefCell<Option<Staging>>>,
}

/// A placement staged on the bench's prototype, with the projection it was staged over.
type Staging = (bench::Placement, Projection);

impl Overlay {
    pub(crate) fn new(w: &mut World) -> Overlay {
        Overlay {
            marks: w.signal(Arc::new(BTreeMap::new())),
            holes: Rc::default(),
            stage: w.signal(None),
            held: Rc::default(),
        }
    }

    /// Escape on `n` cancels the placement being staged; other keys go on as before.
    pub(crate) fn escape(&self, w: &mut World, n: NodeIdx) {
        let stage = self.stage;
        look::on_key(w, n, move |w, _, ks, _| {
            if ks != keysym::ESCAPE || w.peek(stage).flatten().is_none() {
                return false;
            }
            w.set(stage, None);
            true
        });
    }
}

/// The hole whose drawn box is nearest `drop`, within one box of it: where a dragged part lands.
/// Each hole is its name and its box, `[x, y, w, h]`, in the same space as `drop`.
pub(crate) fn hole_at(drop: [f32; 2], holes: &[(String, [f32; 4])]) -> Option<String> {
    holes
        .iter()
        .map(|(name, b)| {
            let centre = [b[0] + b[2] / 2.0, b[1] + b[3] / 2.0];
            let d = ((drop[0] - centre[0]).powi(2) + (drop[1] - centre[1]).powi(2)).sqrt();
            (d, b[2].max(b[3]), name)
        })
        .filter(|(d, reach, _)| d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, _, name)| name.clone())
}

/// The hole under a drag that began at `point` of `control` and moved `travel`: only holes in the
/// same item and slot as the control are compared.
fn hole_under(
    w: &World,
    control: NodeIdx,
    point: [f32; 2],
    travel: [f32; 2],
    holes: &[(NodeIdx, String)],
) -> Option<String> {
    let (item, slot, b) = w.region_of(control)?;
    let drop = [b[0] + point[0] + travel[0], b[1] + point[1] + travel[1]];
    let boxes: Vec<(String, [f32; 4])> = holes
        .iter()
        .filter_map(|(n, name)| {
            let (i, s, hb) = w.region_of(*n)?;
            (i == item && s == slot).then(|| (name.clone(), hb))
        })
        .collect();
    hole_at(drop, &boxes)
}

/// The libraries of the session as it stands, and the candidate `key` names in them.
fn find(shared: &Shared, key: &Key) -> (Libraries, Option<Candidate>) {
    let libraries = libraries::collect(&shared.session.borrow());
    let found = libraries.parts.iter().find(|c| key_of(c) == *key).cloned();
    (libraries, found)
}

/// Stage `pick`, its first hole the selected contact when one is selected.
fn begin(w: &mut World, shared: &Shared, stage: Signal<Option<Stage>>, pick: Pick) {
    let first = super::selected_contact(shared);
    w.set(
        stage,
        Some(Stage {
            pick,
            first,
            quarter_turns: 0,
            flipped: false,
        }),
    );
}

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

/// The staged part's title and its package: the library candidate's, or the sheet part's.
fn staged_part(shared: &Shared, pick: &Pick) -> Result<(String, lince_ecad::Part), String> {
    match pick {
        Pick::Library(key) => {
            let candidate = find(shared, key).1.ok_or_else(|| {
                format!(
                    "{} is no longer in the {} library {}",
                    key.2,
                    key.0.name(),
                    key.1
                )
            })?;
            let part = candidate
                .part
                .clone()
                .map_err(|why| format!("{} cannot be placed: {why}", candidate.title()))?;
            Ok((candidate.title(), part))
        }
        Pick::Sheet(reference) => {
            let (drawn, part) = seat::drawn_part(&shared.session.borrow(), reference)?;
            Ok((
                format!(
                    "{} · {} · drawn on the sheet",
                    drawn.reference, drawn.symbol
                ),
                part,
            ))
        }
    }
}

/// The preview of `stage` on the session's board with the staged part's title, or why there is
/// none.
fn previewed(shared: &Shared, stage: &Stage) -> Result<(String, seat::Preview), String> {
    let (title, part) = staged_part(shared, &stage.pick)?;
    let first = stage.first.clone().ok_or_else(|| {
        format!(
            "{} is staged. Choose its first hole: drop it on a hole, press a hole, or type one \
             into First hole and press Enter.",
            stage.pick.name()
        )
    })?;
    let session = shared.session.borrow();
    let layout = super::protoboard::board_of(&session)?
        .ok_or("This project has no protoboard yet. Choose Add → Add protoboard first.")?;
    let contacts = super::protoboard::contacts_of(&session)?;
    let preview = seat::preview(
        &layout,
        &contacts,
        &part,
        &Pose {
            first,
            quarter_turns: stage.quarter_turns,
            flipped: stage.flipped,
        },
    )?;
    Ok((title, preview))
}

/// `stage` held on the bench's prototype through its guarded staging
/// ([`lince_ailuros_project::bench::stage`], a `Provisional` placement): a part the sheet draws
/// over the sheet as it is, a library part over the sheet as its insertion would draw it, so
/// the guard that accepts the insertion is the one that previews it. Nothing is written.
fn guarded(shared: &Shared, stage: &Stage) -> Result<Staging, String> {
    let first = stage.first.clone().ok_or("no first hole yet")?;
    let pose = Pose {
        first,
        quarter_turns: stage.quarter_turns,
        flipped: stage.flipped,
    };
    let session = shared.session.borrow();
    let layout = super::protoboard::board_of(&session)?.ok_or("no protoboard yet")?;
    let contacts = super::protoboard::contacts_of(&session)?;
    let (kicad, staging) = match &stage.pick {
        Pick::Sheet(reference) => {
            let (drawn, part) = seat::drawn_part(&session, reference)?;
            let occurrence = seat::sheet_instance(&drawn)?;
            (Vec::new(), seat::staging_command(occurrence, &part, &pose)?)
        }
        Pick::Library(key) => {
            let candidate = find(shared, key)
                .1
                .ok_or_else(|| format!("{} is no longer in its library", key.2))?;
            // A throwaway generator: previewing never draws from the session's own identities.
            let mut identities = lince_ecad::kicad::Identities::seeded("bench-staging");
            let insertion = seat::insertion(
                &session,
                &layout,
                &contacts,
                &candidate,
                &pose,
                &mut identities,
            )?;
            let Edit::Batch(edits) = insertion.edit else {
                return Err("an insertion is one change set".to_owned());
            };
            let mut kicad = Vec::new();
            let mut staging = None;
            for edit in edits {
                match edit {
                    Edit::Sheet(one) => kicad.push(one),
                    Edit::Bench(Command::Seat {
                        occurrence,
                        anchor_pin,
                        anchor_hole,
                        quarter_turns,
                    }) => {
                        staging = Some(Command::Provisional {
                            occurrence,
                            anchor_pin,
                            anchor_hole,
                            quarter_turns,
                        });
                    }
                    _ => {}
                }
            }
            (kicad, staging.ok_or("the insertion seats nothing")?)
        }
    };
    let projection = bench::project_with(session.sources(), &kicad).map_err(|e| e.to_string())?;
    let placement =
        bench::stage(&projection, &layout, &contacts, &staging).map_err(|e| e.to_string())?;
    Ok((placement, projection))
}

/// The guarded staging in words: where accepting it puts each lead, or why the guard refuses.
fn guarded_text(held: &Result<Staging, String>) -> String {
    match held {
        Ok((placement, _)) => {
            let mut holes: Vec<&str> = placement
                .preview
                .changes
                .iter()
                .filter_map(|(_, _, to)| to.as_deref())
                .collect();
            holes.sort_unstable();
            format!(
                "Held on the bench's prototype (Provisional), not written: accepting it seats \
                 leads in {}",
                holes.join(", ")
            )
        }
        Err(why) => format!("The bench's guard would refuse this placement: {why}"),
    }
}

/// The preview in words: each lead, the polarity, any short and what stops the insertion.
fn preview_text(stage: &Stage, title: &str, preview: &seat::Preview) -> String {
    let mut lines = vec![format!(
        "{title} · first hole {} · {} quarter turn(s){}",
        stage.first.as_deref().unwrap_or("none"),
        stage.quarter_turns,
        if stage.flipped { " · flipped" } else { "" }
    )];
    lines.push(seat::polarity(preview));
    for lead in &preview.leads {
        let at = format!(
            "pin {} (pad {}) → {} at ({}, {})",
            lead.pin,
            lead.pad,
            lead.hole.as_deref().unwrap_or("no hole"),
            super::protoboard::mm(lead.at[0]),
            super::protoboard::mm(lead.at[1])
        );
        lines.push(match &lead.seat {
            Seat::Free => format!("{at}: free"),
            Seat::Blocked(by) => format!("{at}: blocked by {by}"),
            Seat::Incompatible(why) => format!("{at}: incompatible, {why}"),
        });
    }
    lines.extend(preview.shorted.iter().cloned());
    lines.extend(preview.refusals.iter().cloned());
    lines.push(if !preview.ready() {
        "Not insertable as posed: move, turn or cancel it.".to_owned()
    } else if let Pick::Sheet(reference) = &stage.pick {
        format!(
            "Ready: Seat sheet part writes {reference}'s leads and port bindings, and no symbol; \
             Escape cancels."
        )
    } else {
        "Ready: Insert part writes the symbol and the leads together; Escape cancels.".to_owned()
    });
    lines.join("\n")
}

/// The marks of a preview, by hole.
fn preview_marks(preview: &seat::Preview, out: &mut BTreeMap<String, Mark>) {
    for lead in &preview.leads {
        let Some(hole) = &lead.hole else {
            continue;
        };
        let what = format!("pin {}", lead.pin);
        let mark = match &lead.seat {
            Seat::Free => Mark::Lead {
                first: lead.first,
                text: if lead.first {
                    format!("{what} (first lead) previewed here")
                } else {
                    format!("{what} previewed here")
                },
            },
            Seat::Blocked(by) => Mark::Blocked(format!("{what} blocked: {by} is here")),
            Seat::Incompatible(why) => Mark::Incompatible(format!("{what} incompatible: {why}")),
        };
        out.insert(hole.clone(), mark);
    }
}

/// The Parts group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, overlay: &Overlay) {
    let section = group(w, body, "Parts");
    let stage = overlay.stage;
    let query: Signal<Query> = w.signal(Query::default());
    // The status of the last placement action, kept apart from the preview.
    let status: Signal<Arc<str>> = w.signal(Arc::from("no part staged"));

    // Search.
    let row = look::wrap_row(w, section);
    let family = field(w, row, "Search family", "", 110.);
    let wanted = field(w, row, "Search value", "", 80.);
    let package = field(w, row, "Search package", "", 110.);
    let simulation = field(w, row, "Search simulation", "", 80.);
    let search: Rc<dyn Fn(&mut World)> = {
        let v = view.clone();
        Rc::new(move |w: &mut World| {
            match Query::read(
                &look::field_text(w, family),
                &look::field_text(w, wanted),
                &look::field_text(w, package),
                &look::field_text(w, simulation),
            ) {
                Ok(q) => w.set(query, q),
                Err(why) => v.say(w, why),
            }
        })
    };
    for f in [family, wanted, package, simulation] {
        let search = search.clone();
        look::on_submit(w, f, move |w| search(w));
    }
    {
        let search = search.clone();
        look::button(w, row, "Search libraries", move |w| search(w));
    }
    {
        let v = view.clone();
        value(w, section, "Library search", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("Open or start a project to search its libraries.");
            };
            let _ = w.get(shared.turn);
            let q = w.get(query);
            let libraries = libraries::collect(&shared.session.borrow());
            let found = libraries::search(&libraries, &q);
            let mut text = format!(
                "{} of {} part(s) match {}",
                found.len(),
                libraries.parts.len(),
                q.describe()
            );
            if libraries.parts.is_empty() {
                text.push_str(
                    " · the project holds no library part yet: author one in New component, or \
                     keep a supplier part",
                );
            }
            if !libraries.unread.is_empty() {
                text.push_str(&format!(" · unread: {}", libraries.unread.join("; ")));
            }
            Arc::from(text)
        });
    }

    // The results, one control per matching part.
    let host = look::column(w, section, 2.);
    {
        let keys = view.clone();
        let built = view.clone();
        let overlay = overlay.clone();
        look::keyed(
            w,
            host,
            move |w| {
                let Some(shared) = keys.shared(w) else {
                    return Vec::new();
                };
                let _ = w.get(shared.turn);
                let q = w.get(query);
                let libraries = libraries::collect(&shared.session.borrow());
                libraries::search(&libraries, &q)
                    .into_iter()
                    .map(|i| {
                        let c = &libraries.parts[i];
                        (key_of(c), c.title())
                    })
                    .collect::<Vec<_>>()
            },
            move |w, parent, (key, title): &(Key, String)| {
                let v = built.clone();
                let picked = key.clone();
                let n = look::button(w, parent, &format!("Part {title}"), move |w| {
                    let Some(shared) = v.shared(w) else {
                        return;
                    };
                    begin(w, &shared, stage, Pick::Library(picked.clone()));
                });
                overlay.escape(w, n);
                // A drag stages the part and moves its first lead with the pointer, hole by hole.
                let v = built.clone();
                let dragged = key.clone();
                let holes = overlay.holes.clone();
                let from: Rc<Cell<[f32; 2]>> = Rc::default();
                w.on_held(
                    n,
                    Rc::new(move |w: &mut World, n: NodeIdx, held: Held| {
                        let Some(shared) = v.shared(w) else {
                            return;
                        };
                        match held {
                            Held::Begin { point } => {
                                from.set(point);
                                begin(w, &shared, stage, Pick::Library(dragged.clone()));
                            }
                            Held::Move { travel } => {
                                let under = hole_under(w, n, from.get(), travel, &holes.borrow());
                                if let Some(hole) = under
                                    && let Some(mut s) = w.peek(stage).flatten()
                                    && s.first.as_deref() != Some(hole.as_str())
                                {
                                    s.first = Some(hole);
                                    w.set(stage, Some(s));
                                }
                            }
                            Held::End { released } => {
                                if released && let Some(s) = w.peek(stage).flatten() {
                                    v.say(
                                        w,
                                        match &s.first {
                                            Some(hole) => format!(
                                                "{} is staged with its first lead in {hole}. \
                                                 Insert part writes it; Escape cancels.",
                                                s.pick.name()
                                            ),
                                            None => format!(
                                                "{} was dropped off the board: drop it on a hole \
                                                 or type its first hole.",
                                                s.pick.name()
                                            ),
                                        },
                                    );
                                }
                            }
                        }
                    }),
                );
                n
            },
        );
    }

    // Inspect the staged part in place.
    {
        let v = view.clone();
        value(w, section, "Part inspection", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(s) = w.get(stage) else {
                return Arc::from("Pick a part to inspect its ratings, terminal map and models.");
            };
            Arc::from(match &s.pick {
                Pick::Library(key) => match find(&shared, key).1 {
                    Some(c) => libraries::inspect(&c),
                    None => format!("{} is no longer in its library", key.2),
                },
                Pick::Sheet(reference) => {
                    match seat::drawn_part(&shared.session.borrow(), reference) {
                        Ok((drawn, _)) => {
                            let libraries = libraries::collect(&shared.session.borrow());
                            let inspected = libraries
                                .parts
                                .iter()
                                .find(|c| c.lib_id == drawn.symbol)
                                .map(libraries::inspect)
                                .unwrap_or_else(|| {
                                    format!(
                                        "{} is in no library this project searches",
                                        drawn.symbol
                                    )
                                });
                            format!(
                                "{} on the sheet · {} · footprint {} · {inspected}",
                                drawn.reference, drawn.symbol, drawn.footprint
                            )
                        }
                        Err(why) => why,
                    }
                }
            })
        });
    }

    // Pose it.
    let row = look::wrap_row(w, section);
    let first = field(w, row, "First hole", "", 60.);
    {
        let v = view.clone();
        look::on_submit(w, first, move |w| {
            let hole = look::field_text(w, first);
            match w.peek(stage).flatten() {
                Some(mut s) if !hole.is_empty() => {
                    s.first = Some(hole);
                    w.set(stage, Some(s));
                }
                Some(_) => v.say(w, "Type a hole name, such as A10."),
                None => v.say(w, "Pick a part first: press or drag one of the results."),
            }
        });
    }
    overlay.escape(w, first);
    {
        let v = view.clone();
        let n = look::button(w, row, "Rotate", move |w| {
            let Some(mut s) = w.peek(stage).flatten() else {
                return v.say(w, "Pick a part first.");
            };
            s.quarter_turns = (s.quarter_turns + 1) % 4;
            w.set(stage, Some(s));
        });
        overlay.escape(w, n);
    }
    {
        let v = view.clone();
        let n = look::button(w, row, "Flip", move |w| {
            let Some(shared) = v.shared(w) else {
                return;
            };
            let Some(mut s) = w.peek(stage).flatten() else {
                return v.say(w, "Pick a part first.");
            };
            let part = match staged_part(&shared, &s.pick) {
                Ok((_, part)) => part,
                Err(why) => return v.say(w, why),
            };
            let valid = seat::flip_equals(&part);
            match valid {
                Some(q) => {
                    s.flipped = !s.flipped;
                    w.set(stage, Some(s));
                    w.set(
                        status,
                        Arc::from(format!(
                            "turned over: its leads sit as a {q}-quarter turn would put them"
                        )),
                    );
                }
                None => v.say(
                    w,
                    format!(
                        "{} cannot be turned over: its leads are not in one line, so a flipped \
                         package would point them away from the board.",
                        s.pick.name()
                    ),
                ),
            }
        });
        overlay.escape(w, n);
    }
    {
        let v = view.clone();
        let n = look::button(w, row, "Insert part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(s) = w.peek(stage).flatten() else {
                return v.say(w, "Pick a part first: press or drag one of the results.");
            };
            let Some(first) = s.first.clone() else {
                return v.say(w, "Choose the part's first hole first.");
            };
            let key = match &s.pick {
                Pick::Library(key) => key,
                Pick::Sheet(reference) => {
                    return v.say(
                        w,
                        format!(
                            "{reference} is drawn on the sheet already: Seat sheet part seats it \
                             without a second symbol."
                        ),
                    );
                }
            };
            let Some(candidate) = find(&shared, key).1 else {
                return v.say(w, format!("{} is no longer in its library", key.2));
            };
            let built = {
                let session = shared.session.borrow();
                super::protoboard::board_of(&session)
                    .and_then(|layout| {
                        layout.ok_or_else(|| {
                            "This project has no protoboard yet. Choose Add → Add protoboard \
                             first."
                                .to_owned()
                        })
                    })
                    .and_then(|layout| {
                        let contacts = super::protoboard::contacts_of(&session)?;
                        let mut identities = crate::driver::ailuros_project::identities(&shared);
                        seat::insertion(
                            &session,
                            &layout,
                            &contacts,
                            &candidate,
                            &Pose {
                                first,
                                quarter_turns: s.quarter_turns,
                                flipped: s.flipped,
                            },
                            &mut identities,
                        )
                    })
            };
            let insertion = match built {
                Ok(insertion) => insertion,
                Err(why) => return v.say(w, why),
            };
            apply_edit(w, &v, &shared, "Insert part", insertion.edit);
            // Only a written insertion ends the placement: a refusal keeps it staged.
            let written = super::protoboard::contacts_of(&shared.session.borrow())
                .is_ok_and(|c| c.rows().iter().any(|r| r.part == insertion.reference));
            if written {
                w.set(stage, None);
                w.set(
                    status,
                    Arc::from(format!(
                        "inserted {} as {}: {}",
                        candidate.name,
                        insertion.reference,
                        insertion
                            .seated
                            .iter()
                            .map(|(pin, hole)| format!("pin {pin} → {hole}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                );
            }
        });
        overlay.escape(w, n);
    }
    {
        let n = look::button(w, row, "Cancel placement", move |w| w.set(stage, None));
        overlay.escape(w, n);
    }

    // Seat a part the sheet already draws.
    let row = look::wrap_row(w, section);
    let reference = field(w, row, "Sheet reference", "", 60.);
    {
        let v = view.clone();
        look::on_submit(w, reference, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, reference).trim().to_owned();
            let drawn = seat::drawn_part(&shared.session.borrow(), &typed);
            let seated = super::protoboard::contacts_of(&shared.session.borrow())
                .map(|c| c.rows().iter().any(|r| r.part == typed));
            match (drawn, seated) {
                (Err(why), _) | (_, Err(why)) => v.say(w, why),
                (Ok(_), Ok(true)) => v.say(
                    w,
                    format!("{typed} is already seated: move or remove its leads instead."),
                ),
                (Ok((drawn, _)), Ok(false)) => {
                    begin(w, &shared, stage, Pick::Sheet(drawn.reference));
                }
            }
        });
    }
    overlay.escape(w, reference);
    {
        let v = view.clone();
        let n = look::button(w, row, "Seat sheet part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(s) = w.peek(stage).flatten() else {
                return v.say(
                    w,
                    "Type a sheet reference, such as R1, into Sheet reference and press Enter.",
                );
            };
            let Pick::Sheet(drawn) = s.pick.clone() else {
                return v.say(
                    w,
                    format!(
                        "{} is a library part: Insert part places it. Seat sheet part seats a \
                         part the sheet already draws.",
                        s.pick.name()
                    ),
                );
            };
            let Some(first) = s.first.clone() else {
                return v.say(w, "Choose the part's first hole first.");
            };
            let built = {
                let session = shared.session.borrow();
                super::protoboard::board_of(&session)
                    .and_then(|layout| {
                        layout.ok_or_else(|| {
                            "This project has no protoboard yet. Choose Add → Add protoboard \
                             first."
                                .to_owned()
                        })
                    })
                    .and_then(|layout| {
                        let contacts = super::protoboard::contacts_of(&session)?;
                        let mut identities = crate::driver::ailuros_project::identities(&shared);
                        seat::seating(
                            &session,
                            &layout,
                            &contacts,
                            &drawn,
                            &Pose {
                                first,
                                quarter_turns: s.quarter_turns,
                                flipped: s.flipped,
                            },
                            &mut identities,
                        )
                    })
            };
            let seating = match built {
                Ok(seating) => seating,
                Err(why) => return v.say(w, why),
            };
            apply_edit(w, &v, &shared, "Seat sheet part", seating.edit);
            // Only a written seating ends the placement: a refusal keeps it staged.
            let written = super::protoboard::contacts_of(&shared.session.borrow())
                .is_ok_and(|c| c.rows().iter().any(|r| r.part == seating.reference));
            if written {
                w.set(stage, None);
                w.set(
                    status,
                    Arc::from(format!(
                        "seated {} from the sheet: {}",
                        seating.reference,
                        seating
                            .seated
                            .iter()
                            .map(|(pin, hole)| format!("pin {pin} → {hole}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                );
            }
        });
        overlay.escape(w, n);
    }
    look::status(w, section, "Placement status", move |w| w.get(status));
    {
        let v = view.clone();
        let held = overlay.held.clone();
        value(w, section, "Placement preview", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(s) = w.get(stage) else {
                return Arc::from("no part staged");
            };
            Arc::from(match previewed(&shared, &s) {
                Ok((title, preview)) => {
                    let mut text = preview_text(&s, &title, &preview);
                    if preview.ready() {
                        // The placement is held on the prototype while it is staged, so Escape
                        // can cancel it there.
                        let kept = guarded(&shared, &s);
                        text.push('\n');
                        text.push_str(&guarded_text(&kept));
                        *held.borrow_mut() = kept.ok();
                    } else {
                        held.borrow_mut().take();
                    }
                    text
                }
                Err(why) => why,
            })
        });
    }
    {
        let v = view.clone();
        value(w, section, "Terminal leads", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(selected) = shared.selected() else {
                return Arc::from("no terminal selected");
            };
            Arc::from(
                match seat::terminal_holes(&shared.session.borrow(), &selected.key) {
                    Ok(Some((_, line))) => line,
                    Ok(None) => "the selection names no sheet pin or board pad".to_owned(),
                    Err(why) => why,
                },
            )
        });
    }

    {
        let v = view.clone();
        value(w, section, "Strip and net", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let Some(selected) = shared.selected() else {
                return Arc::from("no terminal selected");
            };
            // On a highlight that cannot be read, nothing is drawn and this says why.
            Arc::from(
                match super::marks::of(&shared.session.borrow(), &selected.key) {
                    Ok(Some(marked)) => marked.line,
                    Ok(None) => "the selection names no terminal with a lead".to_owned(),
                    Err(why) => format!("nothing is marked: {why}"),
                },
            )
        });
    }

    // Staging and cancelling say so; an insertion has already said what it wrote. A cancelled
    // placement held on the prototype is cancelled there too (`Cancel`).
    {
        let was = Rc::new(Cell::new(false));
        let held = overlay.held.clone();
        w.effect(move |w| {
            let now = w.get(stage).is_some();
            if now && !was.get() {
                w.set(status, Arc::from("staged: nothing is written yet"));
            } else if !now && was.get() {
                let inserted = w.peek(status).is_some_and(|said| {
                    said.starts_with("inserted ") || said.starts_with("seated ")
                });
                let kept = held.borrow_mut().take();
                if !inserted {
                    let cancelled = kept
                        .map(|(placement, projection)| placement.cancel(&projection).map(|_| ()));
                    w.set(
                        status,
                        Arc::from(match cancelled {
                            Some(Err(why)) => {
                                format!("placement cancelled: nothing was written · {why}")
                            }
                            _ => "placement cancelled: nothing was written".to_owned(),
                        }),
                    );
                }
            }
            was.set(now);
        });
    }

    // The marks: the traced round trip, the selected terminal's leads boxed, the staged leads
    // over them.
    {
        let v = view.clone();
        let marks = overlay.marks;
        w.effect(move |w| {
            let staged = w.get(stage);
            let Some(shared) = v.shared(w) else {
                w.set(marks, Arc::new(BTreeMap::new()));
                return;
            };
            let _ = w.get(shared.turn);
            // The traced round trip first, so what the builder selects or stages is drawn over
            // it. A trace answers through the turn its button bumps.
            let mut out: BTreeMap<String, Mark> =
                power_marks(power::overlay(w, &shared.project)).collect();
            // The actual strip and the intended net next, so the terminal's own leads are boxed
            // over them and a staged lead is drawn over both.
            if let Some(selected) = shared.selected()
                && let Ok(Some(marked)) = super::marks::of(&shared.session.borrow(), &selected.key)
            {
                out.extend(marked.marks);
            }
            if let Some(selected) = shared.selected()
                && let Ok(Some((holes, line))) =
                    seat::terminal_holes(&shared.session.borrow(), &selected.key)
            {
                for hole in holes {
                    out.insert(hole, Mark::Boxed(format!("lead of {line}")));
                }
            }
            if let Some(s) = &staged
                && let Ok((_, preview)) = previewed(&shared, s)
            {
                preview_marks(&preview, &mut out);
            }
            w.set(marks, Arc::new(out));
        });
    }

    // Pressing a hole of the Protoboard view while a part is staged makes it the first hole.
    {
        let v = view.clone();
        w.effect(move |w| {
            let Some(shared) = v.shared(w) else {
                return;
            };
            let _ = w.get(shared.turn);
            let Some(hole) = super::selected_contact(&shared) else {
                return;
            };
            if let Some(mut s) = w.peek(stage).flatten()
                && s.first.as_deref() != Some(hole.as_str())
            {
                s.first = Some(hole);
                w.set(stage, Some(s));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_lands_on_the_nearest_hole_within_one_box() {
        // Two 6 px holes 14 px apart, centres (13, 13) and (27, 13).
        let holes = vec![
            ("A1".to_owned(), [10.0, 10.0, 6.0, 6.0]),
            ("A2".to_owned(), [24.0, 10.0, 6.0, 6.0]),
        ];
        assert_eq!(hole_at([13.0, 13.0], &holes).as_deref(), Some("A1"));
        // 2 px left of A2's centre and 12 px from A1's: A2.
        assert_eq!(hole_at([25.0, 13.0], &holes).as_deref(), Some("A2"));
        // Exactly one box (6 px) below A1's centre still lands; one more pixel does not.
        assert_eq!(hole_at([13.0, 19.0], &holes).as_deref(), Some("A1"));
        assert_eq!(hole_at([13.0, 20.0], &holes), None);
        assert_eq!(hole_at([100.0, 100.0], &holes), None);
    }

    /// 12, "Overlay the round trip": a traced divider's supply holes and return holes are two
    /// marks of their own. J1 supplies 5 V from A1 and takes the return at A6; W1 joins strip 1
    /// to 3, W2 strip 5 to 6, and the load U1 sits across C3 and C5. The supply runs A1, B1, B3,
    /// C3 and the return C5, B5, B6, A6.
    #[test]
    fn a_traced_divider_marks_its_supply_and_return_holes() {
        use lince_ailuros_project::bench::{JumperDoc, LayoutDoc};
        use lince_ailuros_project::power::record::{Pin, Stated};
        use lince_ailuros_project::session::{Seed, Session};

        let (mut session, _) =
            Session::new_project("Divider", Seed::Experiment).expect("a project");
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).expect("a board");
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).expect("a jumper");
        }
        let source = lince_ailuros_package::Role::Source;
        session
            .stage_source("bench/layout.json", layout.write().expect("writes"), source)
            .expect("staged");
        session
            .stage_source(
                "bench/contacts.csv",
                b"part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nU1,1,C3\nU1,2,C5\n\
                  W2,1,B5\nW2,2,B6\n"
                    .to_vec(),
                source,
            )
            .expect("staged");
        power::state_supply(&mut session, "J1.1", "J1.2", 5.0, "bench supply display")
            .expect("supply");
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6"] {
            power::set_contact(
                &mut session,
                hole,
                0.0125,
                Stated::Measured,
                "four-wire meter",
            )
            .expect("contact");
        }
        for part in ["W1", "W2"] {
            power::set_conductor_in(&mut session, part, None, 0.01, (Stated::Measured, "four-wire meter"))
                .expect("measured jumper");
        }
        let load = Pin {
            part: "U1".to_owned(),
            pin: "1".to_owned(),
        };
        power::state_load(&mut session, load, "U1.2", 2.0, Some(4.70), "trial limit")
            .expect("load");
        let traced = power::trace_in(&mut session, "U1").expect("traced");

        // What `power::overlay` answers for this trace, through Devices' own mapping.
        let overlay = power::overlay_of(session.project(), &traced);
        let marks: BTreeMap<String, Mark> = power_marks(overlay).collect();
        let supply: Vec<&str> = marks
            .iter()
            .filter(|(_, m)| matches!(m, Mark::Supply(_)))
            .map(|(hole, _)| hole.as_str())
            .collect();
        let ret: Vec<&str> = marks
            .iter()
            .filter(|(_, m)| matches!(m, Mark::Return(_)))
            .map(|(hole, _)| hole.as_str())
            .collect();
        assert_eq!(supply, ["A1", "B1", "B3", "C3"]);
        assert_eq!(ret, ["A6", "B5", "B6", "C5"]);
        assert_eq!(
            marks.len(),
            8,
            "every hole of the round trip is marked once"
        );
        assert!(
            marks["A1"].text().starts_with("supply of U1 · "),
            "{}",
            marks["A1"].text()
        );
        assert!(
            marks["A6"].text().starts_with("return of U1 · "),
            "{}",
            marks["A6"].text()
        );
    }
}
