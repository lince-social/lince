//! Wires on the bench (Workbench, the fourth "Start with a blank bench" checkbox): start a wire at
//! a socket or a terminal, add bends, select a destination and preview the contacts it changes;
//! move either end, remove the jumper, or duplicate a small assembly.
//!
//! Controls: `Start wire`, `Add bend` with the field `Bend at`, `Place wire`, `Pick up wire end`,
//! `Pick up lead`, `Lift lead`, `Remove wire`, `Cancel wire`; `Duplicate holes`, `Duplicate to`
//! and `Duplicate`. Labels: `Wire preview` and `Wire ends`.
//!
//! A part's lead is wiring too (Workbench, "Recompute connectivity on a wiring edit"): `Pick up
//! lead` stages the lead in the selected hole and `Place wire` moves it to the selected hole, and
//! `Lift lead` takes it off the board ([`plan_lift`]), each one guarded edit that Undo reverses.
//!
//! - **A wire is a jumper.** Its two ends are rows of `bench/contacts.csv` under a `W` reference,
//!   its bends and colour are `bench/layout.json`'s; both change in one guarded edit, which Undo
//!   takes back whole. Placing a wire is Attach and moving an end is Reconnect, each accepted on
//!   the bench's prototype, the guard, before either file is written.
//! - **Only its ends make contact.** Connectivity is read from the ends alone
//!   ([`lince_ailuros_project::bench::groups`]): a bend over a hole, a crossing with another wire
//!   or a body near one joins nothing.
//! - **The preview names the contacts that change conductor** before anything is written: the
//!   terminal groups the edit makes and the ones it dissolves.
//! - **Snap by physical pitch; pick by screen distance.** A bend lands on the board's pitch grid,
//!   whatever the zoom ([`snap`]). A hole is picked within a fixed number of screen pixels
//!   ([`super::assembly::pick`]), whatever the zoom: the two never share a tolerance.
//! - **Both ends of a selected wire are labelled**, in the picture over every body and in `Wire
//!   ends`, which says when one is hidden from above.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{Command, Contacts, JumperDoc, LayoutDoc, Tip, groups};
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::assembly::{Camera, assembly_of, hidden_by};
use super::libraries::{self, Candidate};
use super::protoboard::{board_of, contacts_of};
use super::seat::{self, Pose};
use super::{CONTACTS, LAYOUT};
use crate::driver::ailuros_project::{Castle, Shared, apply_edit, caption, group, value};

/// A new wire's insulation colour. Appearance only: never a connection.
const RGB: [u8; 3] = [200, 40, 40];

/// The wire being drawn, or the wire end being moved, until it is placed or cancelled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stage {
    /// A new wire from the hole `start`, through `bends` (board positions on the pitch, nm).
    New { start: String, bends: Vec<[i64; 2]> },
    /// The end `pin` of the jumper `part`, or the lead `pin` of the part `part`, picked up from
    /// the hole `from`.
    Move {
        part: String,
        pin: String,
        from: String,
    },
}

/// One wire edit, ready to apply, and what it changes.
#[derive(Clone, Debug)]
pub(crate) struct Planned {
    pub(crate) edit: Edit,
    /// What the wire is, then every terminal group the edit makes or dissolves.
    pub(crate) lines: Vec<String>,
}

/// The hole a wire starts in. A free socket is itself; a socket a lead holds, or a terminal with
/// a lead on the bench, starts the wire in the nearest free hole of that lead's conductor.
pub(crate) fn start_of(
    session: &Session,
    layout: &LayoutDoc,
    contacts: &Contacts,
    selected: &ObjectKey,
) -> Result<String, String> {
    let hole = match selected {
        ObjectKey::Contact { hole } => hole.clone(),
        ObjectKey::SheetPin { .. } | ObjectKey::BoardPad { .. } | ObjectKey::Port { .. } => {
            match seat::terminal_holes(session, selected)? {
                Some((holes, line)) => holes
                    .into_iter()
                    .next()
                    .ok_or_else(|| format!("{line}: no lead of it is on the bench to start at"))?,
                None => return Err("the selection names no terminal of the sheet".to_owned()),
            }
        }
        _ => {
            return Err(
                "select a socket, or a terminal with a lead on the bench, to start a wire"
                    .to_owned(),
            );
        }
    };
    nearest_free(layout, contacts, &hole)
}

/// `hole` when it is free, else the nearest free hole of its conductive group.
pub(super) fn nearest_free(layout: &LayoutDoc, contacts: &Contacts, hole: &str) -> Result<String, String> {
    let at = layout
        .holes
        .get(hole)
        .ok_or_else(|| format!("the board has no hole {hole}"))?;
    let occupied = contacts.occupied();
    if !occupied.contains_key(hole) {
        return Ok(hole.to_owned());
    }
    let groups = layout.conductors(None);
    layout
        .holes
        .iter()
        .filter(|(name, _)| groups.get(name.as_str()) == groups.get(hole) && !occupied.contains_key(name.as_str()))
        .min_by_key(|(name, h)| {
            let (dx, dy) = (
                i128::from(h.at[0] - at.at[0]),
                i128::from(h.at[1] - at.at[1]),
            );
            (dx * dx + dy * dy, (*name).clone())
        })
        .map(|(name, _)| name.clone())
        .ok_or_else(|| {
            format!(
                "{hole} holds {} and its conductor {} has no free hole to start a wire in",
                occupied[hole], at.group
            )
        })
}

/// `at` on the board's pitch grid, nm: the grid runs through the board's first hole, one pitch
/// apart in both directions. A physical length, so the zoom of a view never moves it.
pub(crate) fn snap(layout: &LayoutDoc, at: [i64; 2]) -> [i64; 2] {
    let pitch = layout.pitch_nm.max(1);
    let origin = [0, 1].map(|k| layout.holes.values().map(|h| h.at[k]).min().unwrap_or(0));
    [0, 1].map(|k| {
        let steps = ((at[k] - origin[k]) as f64 / pitch as f64).round() as i64;
        origin[k] + steps * pitch
    })
}

/// A typed bend, `x, y` in millimetres on the board, as nm.
pub(crate) fn typed_bend(text: &str) -> Result<[i64; 2], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    let [x, y] = parts.as_slice() else {
        return Err(format!(
            "Bend at {text:?}: type the board position as x, y in millimetres, such as 5.08, 2.54"
        ));
    };
    let mm = |v: &str| {
        v.trim_end_matches("mm")
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| (v * 1e6).round() as i64)
            .ok_or_else(|| format!("Bend at {text:?}: {v:?} is not a length in millimetres"))
    };
    Ok([mm(*x)?, mm(*y)?])
}

/// The next free jumper identity and reference: one above every declared jumper id, and the
/// first `W<n>` neither the layout nor the contact table uses.
fn next_jumper(layout: &LayoutDoc, contacts: &Contacts) -> (u64, String) {
    let id = layout.jumpers.keys().max().map_or(1, |id| id + 1);
    let taken: BTreeSet<&str> = contacts
        .rows()
        .iter()
        .map(|r| r.part.as_str())
        .chain(layout.jumper_parts())
        .collect();
    let part = (1u64..)
        .map(|n| format!("W{n}"))
        .find(|p| !taken.contains(p.as_str()))
        .unwrap_or_default();
    (id, part)
}

/// Every terminal group `after` makes that `before` did not have, and every one it dissolves, as
/// lines: the contacts an edit changes, before it is written.
fn affected(before: (&LayoutDoc, &Contacts), after: (&LayoutDoc, &Contacts)) -> Vec<String> {
    let was: BTreeSet<BTreeSet<String>> = groups(before.0, before.1).into_iter().collect();
    let now: BTreeSet<BTreeSet<String>> = groups(after.0, after.1).into_iter().collect();
    let join = |g: &BTreeSet<String>| g.iter().cloned().collect::<Vec<_>>().join(", ");
    let mut out: Vec<String> = now
        .difference(&was)
        .map(|g| format!("now one conductor: {}", join(g)))
        .collect();
    out.extend(
        was.difference(&now)
            .map(|g| format!("no longer one conductor: {}", join(g))),
    );
    if out.is_empty() {
        out.push("no terminal changes conductor".to_owned());
    }
    out
}

/// A free hole of the board for a wire end, or why not.
fn free(layout: &LayoutDoc, contacts: &Contacts, hole: &str) -> Result<(), String> {
    if !layout.holes.contains_key(hole) {
        return Err(format!("the board has no hole {hole}"));
    }
    match contacts.occupied().get(hole) {
        Some(by) => Err(format!("{hole} already holds {by}")),
        None => Ok(()),
    }
}

/// A new jumper from `start` through `bends` to `end`.
pub(crate) fn plan_new(
    layout: &LayoutDoc,
    contacts: &Contacts,
    start: &str,
    bends: &[[i64; 2]],
    end: &str,
) -> Result<Planned, String> {
    let (mut layout_after, mut after) = (layout.clone(), contacts.clone());
    let (_, mut plan) = append_wire(&mut layout_after, &mut after, start, bends, end)?;
    plan.lines.extend(affected((layout, contacts), (&layout_after, &after)));
    Ok(plan)
}

/// Reserve both free sockets on a scratch board while planning a bundle.
/// The returned edits still go through the ordinary guarded prototype.
pub(super) fn append_wire(
    layout: &mut LayoutDoc,
    contacts: &mut Contacts,
    start: &str,
    bends: &[[i64; 2]],
    end: &str,
) -> Result<(u64, Planned), String> {
    if start == end {
        return Err(format!(
            "a wire needs two holes; {start} is where it starts"
        ));
    }
    free(layout, contacts, start)?;
    free(layout, contacts, end)?;
    let (id, part) = next_jumper(layout, contacts);
    let jumper = JumperDoc {
        part: part.clone(),
        bends: bends.to_vec(),
        rgb: RGB,
    };
    layout
        .define_jumper(id, jumper.clone())
        .map_err(|e| e.to_string())?;
    for (pin, socket) in [("1", start), ("2", end)] {
        contacts
            .occupy(&part, pin, socket)
            .map_err(|e| e.to_string())?;
    }
    let lines = vec![format!(
        "{part}: {start} → {end}{}",
        match bends.len() {
            0 => String::new(),
            n => format!(" through {n} bend(s)"),
        }
    )];
    // Declared, then attached through the prototype guard, which writes its two end rows.
    let attach = Command::Attach {
        id,
        ends: [start.to_owned(), end.to_owned()],
        bends: jumper.bends.clone(),
        rgb: jumper.rgb,
    };
    let edit = Edit::Batch(vec![
        Edit::Bench(Command::DefineJumper { id, jumper }),
        Edit::Bench(attach),
    ]);
    Ok((id, Planned { edit, lines }))
}

/// The jumper end in `hole`: its part and pin.
pub(crate) fn wire_at(
    layout: &LayoutDoc,
    contacts: &Contacts,
    hole: &str,
) -> Option<(String, String)> {
    let jumpers = layout.jumper_parts();
    contacts
        .rows()
        .iter()
        .find(|r| r.socket == hole && jumpers.contains(r.part.as_str()))
        .map(|r| (r.part.clone(), r.pin.clone()))
}

/// The part lead in `hole`, never a jumper's end: its part and pin.
pub(crate) fn lead_at(
    layout: &LayoutDoc,
    contacts: &Contacts,
    hole: &str,
) -> Result<(String, String), String> {
    let row = contacts
        .rows()
        .iter()
        .find(|r| r.socket == hole)
        .ok_or_else(|| format!("{hole} holds no lead"))?;
    if layout.jumper_parts().contains(row.part.as_str()) {
        return Err(format!(
            "{hole} holds an end of wire {}: Pick up wire end moves it, Remove wire takes it out",
            row.part
        ));
    }
    Ok((row.part.clone(), row.pin.clone()))
}

/// The part lead in `hole` lifted off the board: its contact row goes, the part and its sheet
/// stay. Its conductor loses that terminal, which the preview names.
pub(crate) fn plan_lift(
    layout: &LayoutDoc,
    contacts: &Contacts,
    hole: &str,
) -> Result<Planned, String> {
    let (part, pin) = lead_at(layout, contacts, hole)?;
    let mut after = contacts.clone();
    after.vacate(&part, &pin).map_err(|e| e.to_string())?;
    let mut lines = vec![format!("{part}.{pin} lifted from {hole}")];
    lines.extend(affected((layout, contacts), (layout, &after)));
    Ok(Planned {
        edit: Edit::Bench(Command::Vacate { part, pin }),
        lines,
    })
}

/// The end `pin` of jumper `part` moved to `to`.
pub(crate) fn plan_move(
    layout: &LayoutDoc,
    contacts: &Contacts,
    part: &str,
    pin: &str,
    to: &str,
) -> Result<Planned, String> {
    let from = contacts
        .socket_of(part, pin)
        .ok_or_else(|| format!("{part} has no end {pin} on the bench"))?
        .to_owned();
    if from == to {
        return Err(format!("{part}.{pin} is already in {to}"));
    }
    free(layout, contacts, to)?;
    let mut after = contacts.clone();
    after.vacate(part, pin).map_err(|e| e.to_string())?;
    after.occupy(part, pin, to).map_err(|e| e.to_string())?;
    let mut lines = vec![format!("{part} end {pin}: {from} → {to}")];
    lines.extend(affected((layout, contacts), (layout, &after)));
    // A jumper's end moves through the prototype guard (Reconnect); a part's lead bent to another
    // hole is no rigid seat, so its row moves in the contact table.
    let jumper = layout
        .jumpers
        .iter()
        .find(|(_, j)| j.part == part)
        .map(|(&id, _)| id);
    let edit = match (jumper, pin) {
        (Some(id), "1" | "2") => Edit::Bench(Command::Reconnect {
            id,
            tip: if pin == "1" { Tip::Start } else { Tip::End },
            hole: to.to_owned(),
        }),
        _ => Edit::Batch(vec![
            Edit::Bench(Command::Vacate {
                part: part.to_owned(),
                pin: pin.to_owned(),
            }),
            Edit::Bench(Command::Occupy {
                part: part.to_owned(),
                pin: pin.to_owned(),
                socket: to.to_owned(),
            }),
        ]),
    };
    Ok(Planned { edit, lines })
}

/// Jumper `part` removed: its two contact rows and its declared route, as one edit of both bench
/// sources.
pub(crate) fn plan_remove(
    layout: &LayoutDoc,
    contacts: &Contacts,
    part: &str,
) -> Result<Planned, String> {
    let mut layout_after = layout.clone();
    let before = layout_after.jumpers.len();
    layout_after.jumpers.retain(|_, j| j.part != part);
    if layout_after.jumpers.len() == before {
        return Err(format!("{part} is not a jumper of this board"));
    }
    let mut after = contacts.clone();
    let pins: Vec<String> = contacts
        .rows()
        .iter()
        .filter(|r| r.part == part)
        .map(|r| r.pin.clone())
        .collect();
    for pin in &pins {
        after.vacate(part, pin).map_err(|e| e.to_string())?;
    }
    let mut lines = vec![format!("{part} removed")];
    lines.extend(affected((layout, contacts), (&layout_after, &after)));
    let edit = Edit::Batch(vec![
        Edit::Source {
            path: LAYOUT.to_owned(),
            bytes: layout_after.write().map_err(|e| e.to_string())?,
        },
        Edit::Source {
            path: CONTACTS.to_owned(),
            bytes: after.write(&|object| object.key.to_string()),
        },
    ]);
    Ok(Planned { edit, lines })
}

/// Both ends of jumper `part`, each with what hides it from straight above, if anything.
pub(crate) fn ends_text(
    contacts: &Contacts,
    part: &str,
    hidden: &dyn Fn(&str) -> Option<String>,
) -> Result<String, String> {
    let ends = contacts.ends_of(part).map_err(|e| e.to_string())?;
    let said: Vec<String> = ends
        .iter()
        .enumerate()
        .map(|(i, hole)| match hidden(hole) {
            Some(by) => format!("end {} at {hole}, hidden under {by}", i + 1),
            None => format!("end {} at {hole}", i + 1),
        })
        .collect();
    Ok(format!("{part} · {}", said.join(" · ")))
}

/// The holes of the rectangle `range` names (`A10:E14`, two corner holes) and its first corner.
fn rectangle(layout: &LayoutDoc, range: &str) -> Result<(BTreeSet<String>, String), String> {
    let (a, b) = range.split_once(':').ok_or_else(|| {
        format!("Duplicate holes {range:?}: name two corner holes, such as A10:E14")
    })?;
    let (a, b) = (a.trim(), b.trim());
    let at = |h: &str| {
        layout
            .holes
            .get(h)
            .map(|h| h.at)
            .ok_or_else(|| format!("the board has no hole {h}"))
    };
    let (p, q) = (at(a)?, at(b)?);
    let (lo, hi) = (
        [p[0].min(q[0]), p[1].min(q[1])],
        [p[0].max(q[0]), p[1].max(q[1])],
    );
    let inside = layout
        .holes
        .iter()
        .filter(|(_, h)| (0..2).all(|k| lo[k] <= h.at[k] && h.at[k] <= hi[k]))
        .map(|(name, _)| name.clone())
        .collect();
    Ok((inside, a.to_owned()))
}

/// The pose a placed part sits in: the one whose every lead lands in the hole the contact table
/// gives it.
fn pose_of(
    layout: &LayoutDoc,
    contacts: &Contacts,
    reference: &str,
    candidate: &Candidate,
) -> Result<Pose, String> {
    let part = candidate.part.as_ref().map_err(String::clone)?;
    let first_pin = seat::leads_of(part)?
        .first()
        .map(|(_, t)| t.pin.clone())
        .ok_or_else(|| format!("{reference} has no lead"))?;
    let first = contacts
        .socket_of(reference, &first_pin)
        .ok_or_else(|| format!("{reference}.{first_pin} is not on the bench"))?
        .to_owned();
    // Its own holes are free for the trial: the part is posed where it stands.
    let mut without = Contacts::new();
    for row in contacts.rows().iter().filter(|r| r.part != reference) {
        without
            .occupy(&row.part, &row.pin, &row.socket)
            .map_err(|e| e.to_string())?;
    }
    for flipped in [false, true] {
        for quarter_turns in 0..4u8 {
            let pose = Pose {
                first: first.clone(),
                quarter_turns,
                flipped,
            };
            let Ok(preview) = seat::preview(layout, &without, part, &pose) else {
                continue;
            };
            let fits = preview.refusals.is_empty()
                && !preview.leads.is_empty()
                && preview
                    .leads
                    .iter()
                    .all(|lead| lead.hole.as_deref() == contacts.socket_of(reference, &lead.pin));
            if fits {
                return Ok(pose);
            }
        }
    }
    Err(format!(
        "{reference}'s leads sit in no pose {} can take, so it cannot be duplicated as it stands",
        candidate.lib_id
    ))
}

/// The assembly in the holes `range` names, duplicated with its first corner moved to `to`: every
/// part and every jumper wholly inside, each part with a new symbol and reference, each jumper
/// with a new reference and its bends moved with it. One guarded edit.
pub(crate) fn plan_duplicate(
    session: &Session,
    layout: &LayoutDoc,
    contacts: &Contacts,
    range: &str,
    to: &str,
    identities: &mut lince_ecad::kicad::Identities,
) -> Result<Planned, String> {
    let (inside, corner) = rectangle(layout, range)?;
    let target = layout
        .holes
        .get(to.trim())
        .ok_or_else(|| format!("the board has no hole {}", to.trim()))?
        .at;
    let origin = layout
        .holes
        .get(&corner)
        .ok_or_else(|| format!("the board has no hole {corner}"))?
        .at;
    let offset = [target[0] - origin[0], target[1] - origin[1]];
    let by_at: BTreeMap<[i64; 2], &str> = layout
        .holes
        .iter()
        .map(|(name, h)| (h.at, name.as_str()))
        .collect();
    let moved = |hole: &str| -> Result<String, String> {
        let at = layout
            .holes
            .get(hole)
            .ok_or_else(|| format!("the board has no hole {hole}"))?
            .at;
        by_at
            .get(&[at[0] + offset[0], at[1] + offset[1]])
            .map(|h| (*h).to_owned())
            .ok_or_else(|| format!("the board has no hole where {hole} would be duplicated to"))
    };
    // The members: every part with a row inside, refused when one of its rows is outside.
    let mut members: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for row in contacts.rows() {
        members
            .entry(row.part.as_str())
            .or_default()
            .push(row.socket.as_str());
    }
    let jumpers = layout.jumper_parts();
    let mut chosen: Vec<&str> = Vec::new();
    for (part, sockets) in &members {
        let within = sockets.iter().filter(|s| inside.contains(**s)).count();
        if within == 0 {
            continue;
        }
        if within < sockets.len() {
            return Err(format!(
                "{part} has a lead outside {range}; duplicating it would tear it apart"
            ));
        }
        chosen.push(*part);
    }
    if chosen.is_empty() {
        return Err(format!("no part and no wire sits inside {range}"));
    }

    let mut layout_now = layout.clone();
    let mut contacts_now = contacts.clone();
    let mut edits = Vec::new();
    let mut lines = Vec::new();
    // Wires first: they carry no symbol.
    for part in chosen.iter().filter(|p| jumpers.contains(**p)) {
        let doc = layout
            .jumpers
            .values()
            .find(|j| j.part == *part)
            .ok_or_else(|| format!("{part} is not a declared jumper"))?;
        let ends = contacts.ends_of(part).map_err(|e| e.to_string())?;
        let (start, end) = (moved(&ends[0])?, moved(&ends[1])?);
        let bends: Vec<[i64; 2]> = doc
            .bends
            .iter()
            .map(|b| [b[0] + offset[0], b[1] + offset[1]])
            .collect();
        let planned = plan_new(&layout_now, &contacts_now, &start, &bends, &end)?;
        let (id, copy) = next_jumper(&layout_now, &contacts_now);
        layout_now
            .define_jumper(
                id,
                JumperDoc {
                    part: copy.clone(),
                    bends,
                    rgb: doc.rgb,
                },
            )
            .map_err(|e| e.to_string())?;
        for (pin, socket) in [("1", &start), ("2", &end)] {
            contacts_now
                .occupy(&copy, pin, socket)
                .map_err(|e| e.to_string())?;
        }
        lines.push(format!("{part} → {copy}: {start} → {end}"));
        flatten(planned.edit, &mut edits);
    }
    // Parts: each placed again from its own library symbol, with its own value, in the same pose.
    let parts: Vec<&str> = chosen
        .iter()
        .copied()
        .filter(|p| !jumpers.contains(*p))
        .collect();
    if !parts.is_empty() {
        let sheet = crate::driver::ailuros_project::circuit::sheet(session)?;
        let drawn = sheet.parts()?;
        let libraries = libraries::collect(session);
        let mut beyond = 0;
        for part in parts {
            let mut found = drawn.iter().filter(|p| p.reference == part);
            let Some(source) = found.next() else {
                return Err(format!("{part} is on the bench but not on the sheet, so it has no symbol to duplicate"));
            };
            if found.next().is_some() {
                return Err(format!("Annotate the copies of {part} separately before duplicating"));
            }
            let placed = source.pins.values().find_map(|pin| sheet.drawing(pin)?.symbol_by_uuid(&pin.symbol))
                .ok_or_else(|| format!("No placed symbol for {part}"))?;
            let mut candidate = libraries
                .parts
                .iter()
                .find(|c| c.lib_id == placed.lib_id)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "{part}'s symbol {} is in none of the project's libraries",
                        placed.lib_id
                    )
                })?;
            candidate.value = placed.value.clone();
            let pose = pose_of(layout, contacts, part, &candidate)?;
            let pose = Pose {
                first: moved(&pose.first)?,
                ..pose
            };
            let insertion = seat::insertion_beyond(
                session,
                &layout_now,
                &contacts_now,
                &candidate,
                &pose,
                identities,
                beyond,
            )?;
            beyond = insertion.right_nm;
            for (pin, socket) in &insertion.seated {
                contacts_now
                    .occupy(&insertion.reference, pin, socket)
                    .map_err(|e| e.to_string())?;
            }
            lines.push(format!(
                "{part} → {}: {}",
                insertion.reference,
                insertion
                    .seated
                    .iter()
                    .map(|(pin, hole)| format!("pin {pin} → {hole}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            flatten(insertion.edit, &mut edits);
        }
    }
    lines.extend(affected((layout, contacts), (&layout_now, &contacts_now)));
    Ok(Planned {
        edit: Edit::Batch(edits),
        lines,
    })
}

/// `edit` added to `out` as its own edits: one flat change set, however its pieces were built.
fn flatten(edit: Edit, out: &mut Vec<Edit>) {
    match edit {
        Edit::Batch(each) => out.extend(each),
        one => out.push(one),
    }
}

/// The board and the contact table as the session holds them.
fn bench(session: &Session) -> Result<(LayoutDoc, Contacts), String> {
    let layout = board_of(session)?
        .ok_or("this project has no protoboard yet; choose Add → Add protoboard")?;
    Ok((layout, contacts_of(session)?))
}

/// The selected contact, or why a wire step needs one.
fn selected_hole(shared: &Shared) -> Result<String, String> {
    super::selected_contact(shared)
        .ok_or_else(|| "select a contact on the Protoboard or the overhead view first".to_owned())
}

/// What the staged wire would change with the selected contact as its destination.
fn staged_plan(shared: &Shared) -> Result<Planned, String> {
    let stage = shared
        .work
        .wire
        .borrow()
        .clone()
        .ok_or("no wire is staged: press Start wire or Pick up wire end")?;
    let session = shared.session.borrow();
    let (layout, contacts) = bench(&session)?;
    // Until a destination is selected, the preview says what is staged.
    let to = selected_hole(shared).map_err(|why| match &stage {
        Stage::New { start, bends } => {
            format!("wire from {start} with {} bend(s): {why}", bends.len())
        }
        Stage::Move { part, pin, from } => {
            format!("{part} end {pin} picked up from {from}: {why}")
        }
    })?;
    match stage {
        Stage::New { start, bends } => plan_new(&layout, &contacts, &start, &bends, &to),
        Stage::Move { part, pin, .. } => plan_move(&layout, &contacts, &part, &pin, &to),
    }
}

/// Apply `planned` as one guarded edit; the stage ends when it lands. `Ok` when it was written,
/// else why not, as the guarded edit said it.
fn commit(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    what: &str,
    planned: Planned,
) -> Result<(), String> {
    let before = shared.session.borrow().generation();
    let what = format!("{what} · {}", planned.lines.join(" · "));
    apply_edit(w, view, shared, &what, planned.edit);
    if shared.session.borrow().generation() == before {
        return Err(w
            .peek(view.notice)
            .map(|said| said.to_string())
            .unwrap_or_default());
    }
    *shared.work.wire.borrow_mut() = None;
    shared.changed(w);
    Ok(())
}

/// The Wires group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Wires");
    let row = look::wrap_row(w, section);
    let button =
        |w: &mut World,
         row: NodeIdx,
         name: &'static str,
         act: fn(&mut World, &Rc<Castle>, &Rc<Shared>) -> Result<String, String>| {
            let v = view.clone();
            look::button(w, row, name, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                match act(w, &v, &shared) {
                    Ok(said) => v.say(w, said),
                    Err(why) => v.say(w, format!("{name}: {why}")),
                }
            });
        };
    button(w, row, "Start wire", |w, _, shared| {
        let start = {
            let session = shared.session.borrow();
            let (layout, contacts) = bench(&session)?;
            let selected = shared
                .selected()
                .ok_or("select a socket or a terminal to start the wire at")?;
            start_of(&session, &layout, &contacts, &selected.key)?
        };
        *shared.work.wire.borrow_mut() = Some(Stage::New {
            start: start.clone(),
            bends: Vec::new(),
        });
        shared.work.pointer_nm.set(None);
        shared.changed(w);
        Ok(format!(
            "Wire started at {start}. Add bends, select its destination, then Place wire. Nothing \
             is written yet."
        ))
    });
    let bend_at = {
        let column = look::column(w, row, 2.);
        caption(w, column, "Bend at");
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(110.)),
            "Bend at",
            "",
            32,
        )
    };
    {
        let v = view.clone();
        look::button(w, row, "Add bend", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, bend_at);
            let said = (|| -> Result<String, String> {
                let layout = bench(&shared.session.borrow())?.0;
                let raw = if typed.trim().is_empty() {
                    shared.work.pointer_nm.get().ok_or(
                        "type the bend in Bend at, or press the overhead view where it goes",
                    )?
                } else {
                    typed_bend(&typed)?
                };
                let at = snap(&layout, raw);
                let mut stage = shared.work.wire.borrow_mut();
                let Some(Stage::New { bends, .. }) = stage.as_mut() else {
                    return Err("start a new wire before adding a bend".to_owned());
                };
                bends.push(at);
                Ok(format!(
                    "Bend {} at {:.2}, {:.2} mm, on the {:.2} mm pitch.",
                    bends.len(),
                    at[0] as f64 / 1e6,
                    at[1] as f64 / 1e6,
                    layout.pitch_nm as f64 / 1e6
                ))
            })();
            shared.changed(w);
            match said {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("Add bend: {why}")),
            }
        });
    }
    button(w, row, "Place wire", |w, v, shared| {
        let planned = staged_plan(shared)?;
        commit(w, v, shared, "Place wire", planned)?;
        Ok("Placed. Undo takes the whole wire edit back.".to_owned())
    });
    let ends = look::wrap_row(w, section);
    button(w, ends, "Pick up wire end", |w, _, shared| {
        let hole = selected_hole(shared)?;
        let (part, pin) = {
            let session = shared.session.borrow();
            let (layout, contacts) = bench(&session)?;
            wire_at(&layout, &contacts, &hole).ok_or_else(|| format!("{hole} holds no wire end"))?
        };
        *shared.work.wire.borrow_mut() = Some(Stage::Move {
            part: part.clone(),
            pin: pin.clone(),
            from: hole.clone(),
        });
        shared.changed(w);
        Ok(format!(
            "{part} end {pin} picked up from {hole}. Select where it goes, then Place wire."
        ))
    });
    button(w, ends, "Pick up lead", |w, _, shared| {
        let hole = selected_hole(shared)?;
        let (part, pin) = {
            let session = shared.session.borrow();
            let (layout, contacts) = bench(&session)?;
            lead_at(&layout, &contacts, &hole)?
        };
        *shared.work.wire.borrow_mut() = Some(Stage::Move {
            part: part.clone(),
            pin: pin.clone(),
            from: hole.clone(),
        });
        shared.changed(w);
        Ok(format!(
            "{part} lead {pin} picked up from {hole}. Select where it goes, then Place wire."
        ))
    });
    button(w, ends, "Lift lead", |w, v, shared| {
        let hole = selected_hole(shared)?;
        let planned = {
            let session = shared.session.borrow();
            let (layout, contacts) = bench(&session)?;
            plan_lift(&layout, &contacts, &hole)?
        };
        commit(w, v, shared, "Lift lead", planned)?;
        Ok("Lifted. Undo seats the lead again.".to_owned())
    });
    button(w, ends, "Remove wire", |w, v, shared| {
        let hole = selected_hole(shared)?;
        let planned = {
            let session = shared.session.borrow();
            let (layout, contacts) = bench(&session)?;
            let (part, _) = wire_at(&layout, &contacts, &hole)
                .ok_or_else(|| format!("{hole} holds no wire end"))?;
            plan_remove(&layout, &contacts, &part)?
        };
        commit(w, v, shared, "Remove wire", planned)?;
        Ok("Removed. Undo puts the wire back whole.".to_owned())
    });
    button(w, ends, "Cancel wire", |w, _, shared| {
        let had = shared.work.wire.borrow_mut().take().is_some();
        shared.changed(w);
        Ok(if had {
            "Wire cancelled: nothing was written.".to_owned()
        } else {
            "No wire was staged.".to_owned()
        })
    });

    let copy = look::wrap_row(w, section);
    let field = |w: &mut World, name: &str, initial: &str| {
        let column = look::column(w, copy, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(110.)),
            name,
            initial,
            32,
        )
    };
    let range = field(w, "Duplicate holes", "A10:E14");
    let target = field(w, "Duplicate to", "A20");
    {
        let v = view.clone();
        look::button(w, copy, "Duplicate", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (range, target) = (look::field_text(w, range), look::field_text(w, target));
            let planned = {
                let session = shared.session.borrow();
                let mut identities = crate::driver::ailuros_project::identities(&shared);
                bench(&session).and_then(|(layout, contacts)| {
                    plan_duplicate(
                        &session,
                        &layout,
                        &contacts,
                        &range,
                        &target,
                        &mut identities,
                    )
                })
            };
            match planned {
                // The guarded edit has said what it wrote, or why nothing.
                Ok(planned) => {
                    let _ = commit(w, &v, &shared, "Duplicate", planned);
                }
                Err(why) => v.say(w, format!("Duplicate wrote nothing: {why}")),
            }
        });
    }

    {
        let v = view.clone();
        value(w, section, "Wire preview", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            if shared.work.wire.borrow().is_none() {
                return Arc::from("no wire staged");
            }
            Arc::from(match staged_plan(&shared) {
                Ok(planned) => format!("would write · {}", planned.lines.join(" · ")),
                Err(why) => why,
            })
        });
    }
    {
        let v = view.clone();
        value(w, section, "Wire ends", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let turn = w.get(shared.turn);
            let Some(hole) = super::selected_contact(&shared) else {
                return Arc::from("no wire selected");
            };
            let session = shared.session.borrow();
            let said = bench(&session).and_then(|(layout, contacts)| {
                let (part, _) = wire_at(&layout, &contacts, &hole)
                    .ok_or_else(|| format!("{hole} holds no wire end"))?;
                // From straight above: what covers each end, read from the assembly's bodies.
                let assembly = assembly_of(&shared.project.0, turn, &session).ok();
                let overhead = Camera::overhead();
                let hidden =
                    |end: &str| assembly.as_ref().and_then(|a| hidden_by(a, &overhead, end));
                ends_text(&contacts, &part, &hidden)
            });
            Arc::from(said.unwrap_or_else(|why| why))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::assembly::{VIEW_W, pick, render};
    use super::super::seat::tests::{blank_divider, seat_at};
    use super::*;
    use lince_ecad::kicad::Identities;
    use lince_ecad::kicad::circuit::ProjectSheet;

    fn apply(session: &mut Session, edit: &Edit) {
        let preview = session.preview(edit).expect("it previews");
        session.apply(preview).expect("it applies");
    }

    /// The blank-sheet divider ([`blank_divider`]) with every part seated by Seat sheet part: J1
    /// in A1, A4 and A7; R1 in B1 and B4; R2 in C4 and C7. Numbered strips 1, 4 and 7 are VIN,
    /// SENSE and RET; R1's body lies over B2 and B3.
    fn seated() -> (Session, Identities) {
        let (mut session, mut ids) = blank_divider();
        for (reference, first) in [("J1", "A1"), ("R1", "B1"), ("R2", "C4")] {
            seat_at(&mut session, &mut ids, reference, first).expect("seated");
        }
        (session, ids)
    }

    fn now(session: &Session) -> (LayoutDoc, Contacts) {
        bench(session).expect("a bench")
    }

    fn conductors(session: &Session) -> BTreeSet<BTreeSet<String>> {
        let (layout, contacts) = now(session);
        groups(&layout, &contacts).into_iter().collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn divider_nets() -> BTreeSet<BTreeSet<String>> {
        BTreeSet::from([
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "R1.2", "R2.1"]),
            set(&["J1.3", "R2.2"]),
        ])
    }

    /// A wire started at a held socket or at a terminal starts in the nearest free hole of that
    /// conductor; its preview names the groups it joins and splits before anything is written;
    /// it is placed, has an end moved and is removed, each as one edit, and Undo puts the removed
    /// wire back whole. The groups are read off the contact table by hand.
    #[test]
    fn a_wire_is_previewed_placed_moved_and_removed_as_one_edit_each() {
        let (mut session, _) = seated();
        assert_eq!(conductors(&session), divider_nets());
        let (layout, contacts) = now(&session);

        // J1.1's socket A1: B1 holds R1.1, so C1, two pitches down the strip, is the nearest
        // free hole of strip 1.
        let at_socket = ObjectKey::Contact {
            hole: "A1".to_owned(),
        };
        assert_eq!(
            start_of(&session, &layout, &contacts, &at_socket).as_deref(),
            Ok("C1")
        );
        // J1 pin 3 selected on the sheet: its lead is in A7, and B7 is free next to it.
        let part = ProjectSheet::read(&crate::driver::ailuros_project::circuit::kicad_files(
            &session,
        ))
        .expect("reads")
        .parts()
        .expect("parts")
        .into_iter()
        .find(|p| p.reference == "J1")
        .expect("J1");
        let pin = &part.pins["3"];
        let at_terminal = ObjectKey::SheetPin {
            sheet_path: pin.path.clone(),
            symbol: pin.symbol.clone(),
            pin: "3".to_owned(),
        };
        assert_eq!(
            start_of(&session, &layout, &contacts, &at_terminal).as_deref(),
            Ok("B7")
        );

        // C1 → D7 joins VIN's strip to RET's: the preview says exactly that, and writes nothing.
        let planned = plan_new(&layout, &contacts, "C1", &[], "D7").expect("planned");
        assert_eq!(
            planned.lines,
            [
                "W1: C1 → D7",
                "now one conductor: J1.1, J1.3, R1.1, R2.2",
                "no longer one conductor: J1.1, R1.1",
                "no longer one conductor: J1.3, R2.2",
            ]
        );
        assert_eq!(conductors(&session), divider_nets());
        apply(&mut session, &planned.edit);
        assert_eq!(
            conductors(&session),
            BTreeSet::from([
                set(&["J1.1", "J1.3", "R1.1", "R2.2"]),
                set(&["J1.2", "R1.2", "R2.1"]),
            ])
        );
        let (layout, contacts) = now(&session);
        assert_eq!(contacts.ends_of("W1").expect("two ends"), ["C1", "D7"]);

        // Its D7 end moved to D9, an empty strip, separates them again.
        let (part, pin) = wire_at(&layout, &contacts, "D7").expect("a wire end");
        assert_eq!((part.as_str(), pin.as_str()), ("W1", "2"));
        let moved = plan_move(&layout, &contacts, &part, &pin, "D9").expect("planned");
        assert_eq!(moved.lines[0], "W1 end 2: D7 → D9");
        apply(&mut session, &moved.edit);
        assert_eq!(conductors(&session), divider_nets());

        // Removed: both rows and its route, as one edit; Undo puts the whole wire back.
        let (layout, contacts) = now(&session);
        let removed = plan_remove(&layout, &contacts, "W1").expect("planned");
        apply(&mut session, &removed.edit);
        let (layout, contacts) = now(&session);
        assert!(!layout.jumper_parts().contains("W1"));
        assert!(contacts.rows().iter().all(|r| r.part != "W1"));
        session.undo().expect("undoes");
        let (layout, contacts) = now(&session);
        assert!(layout.jumper_parts().contains("W1"));
        assert_eq!(contacts.ends_of("W1").expect("two ends"), ["C1", "D9"]);

        // A held hole is refused as a destination, by what holds it.
        assert_eq!(
            plan_new(&layout, &contacts, "E1", &[], "A4").map(|p| p.lines),
            Err("A4 already holds J1.2".to_owned())
        );
    }

    /// A wire from strip 1 to strip 7 bent over SENSE's lead holes B4 and C4, across another
    /// wire's route, joins what the straight wire joins and nothing more: only ends make contact.
    #[test]
    fn a_crossing_or_a_nearby_wire_body_makes_no_contact() {
        let built = |bent: bool| {
            let (mut session, _) = seated();
            let (layout, contacts) = now(&session);
            // A wire whose route runs along row D between two empty strips, under the next one.
            let other = plan_new(&layout, &contacts, "D2", &[], "D6").expect("planned");
            apply(&mut session, &other.edit);
            let (layout, contacts) = now(&session);
            let over = if bent {
                vec![
                    layout.holes["B4"].at,
                    layout.holes["C4"].at,
                    layout.holes["D5"].at,
                ]
            } else {
                Vec::new()
            };
            let planned = plan_new(&layout, &contacts, "E1", &over, "E7").expect("planned");
            apply(&mut session, &planned.edit);
            (planned.lines, conductors(&session))
        };
        let (bent_lines, bent) = built(true);
        let (straight_lines, straight) = built(false);
        assert_eq!(bent_lines[0], "W2: E1 → E7 through 3 bend(s)");
        assert_eq!(bent_lines[1..], straight_lines[1..]);
        assert_eq!(bent, straight);
        assert_eq!(
            bent,
            BTreeSet::from([
                set(&["J1.1", "J1.3", "R1.1", "R2.2"]),
                set(&["J1.2", "R1.2", "R2.1"]),
            ])
        );
    }

    /// A bend snaps to the board's 2.54 mm pitch from wherever the pointer fell, at any zoom; a
    /// hole is picked within the same 8 screen pixels at 4 and at 16 pixels per mm (2 mm and
    /// 0.5 mm of board). B2, under R1's body, is not picked from above unless bodies are seen
    /// through, at either zoom.
    #[test]
    fn bends_snap_by_pitch_and_holes_pick_by_screen_distance_at_two_zooms() {
        let (session, _) = seated();
        let (layout, _) = now(&session);
        let b3 = layout.holes["B3"].at;
        assert_eq!(snap(&layout, [b3[0] + 1_100_000, b3[1] - 1_200_000]), b3);
        assert_eq!(
            snap(&layout, [b3[0] + 1_300_000, b3[1]]),
            [b3[0] + 2_540_000, b3[1]]
        );
        assert_eq!(
            typed_bend("5.08, 2.54").expect("reads"),
            [5_080_000, 2_540_000]
        );
        assert!(typed_bend("5.08").is_err());

        let a = assembly_of("wires-pick", 1, &session).expect("the assembly");
        let overhead = Camera::overhead();
        assert_eq!(hidden_by(&a, &overhead, "B2").as_deref(), Some("R1"));
        assert_eq!(hidden_by(&a, &overhead, "F30"), None);
        let f30 = a.hole("F30").expect("F30");
        let b2 = a.hole("B2").expect("B2");
        for zoom in [4.0, 16.0] {
            let mut camera = Camera::overhead();
            camera.px_per_mm = zoom;
            camera.target = f30;
            let (x, y, _) = camera.project(f30);
            // 6 px off picks it, 9 px off does not, whatever a pixel is on the board.
            assert_eq!(
                pick(&a, &camera, [x + 6.0, y], false).as_deref(),
                Some("F30")
            );
            assert_eq!(pick(&a, &camera, [x + 9.0, y], false), None);
            // The pointer's board point snaps to the hole's own grid point at either zoom.
            let point = camera.board_point(x + 3.0, y - 2.0).expect("overhead");
            assert_eq!(snap(&layout, point), layout.holes["F30"].at);
            // The obscured contact.
            camera.target = b2;
            let (x, y, _) = camera.project(b2);
            assert_eq!(
                pick(&a, &camera, [x + 3.0, y], false),
                None,
                "at {zoom} px/mm"
            );
            assert_eq!(
                pick(&a, &camera, [x + 3.0, y], true).as_deref(),
                Some("B2"),
                "at {zoom} px/mm"
            );
        }
    }

    /// A wire from B2, which R1's body hides from above, to E10: selecting either end labels
    /// both, says which is hidden, and the picture rings the hidden end over the body.
    #[test]
    fn both_ends_of_a_selected_wire_are_labelled_when_one_is_hidden() {
        let (mut session, _) = seated();
        let (layout, contacts) = now(&session);
        let planned = plan_new(&layout, &contacts, "B2", &[], "E10").expect("planned");
        apply(&mut session, &planned.edit);
        let (_, contacts) = now(&session);
        let a = assembly_of("wires-ends", 1, &session).expect("the assembly");
        assert_eq!(a.wire_of("E10").map(|(p, _)| p), Some("W1"));
        let overhead = Camera::overhead();
        let said =
            ends_text(&contacts, "W1", &|end| hidden_by(&a, &overhead, end)).expect("two ends");
        assert_eq!(said, "W1 · end 1 at B2, hidden under R1 · end 2 at E10");

        // Selecting the visible end E10 rings B2 too, over R1's body: 8 px/mm puts the ring
        // 7 px from B2's centre, inside the body.
        let b2 = a.hole("B2").expect("B2");
        let mut camera = Camera::overhead();
        camera.px_per_mm = 8.0;
        camera.target = b2;
        let (x, y, _) = camera.project([b2[0], b2[1], 0.01]);
        let ring = (x.floor() as i64 + 7, y.floor() as i64);
        let at = |px: &[u8], (x, y): (i64, i64)| {
            let i = ((y * i64::from(VIEW_W) + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        let none = std::collections::BTreeSet::new();
        let plain = render(&a, &camera, None, &none, false);
        let marked = render(&a, &camera, Some("E10"), &none, false);
        assert_eq!(at(&marked, ring), [250, 200, 40], "the wire-end ring");
        assert_ne!(at(&plain, ring), [250, 200, 40], "R1's body without it");
    }

    /// R1, R2 and the wire W1 inside B1:E7, duplicated ten strips over as one edit: new
    /// references in the same poses, new symbols with their values and model selections, the
    /// wire with a new reference, and nothing joined to the original. A rectangle that would
    /// tear a part apart is refused.
    #[test]
    fn a_small_assembly_is_duplicated_as_one_edit() {
        let (mut session, mut ids) = seated();
        let (layout, contacts) = now(&session);
        let wire = plan_new(&layout, &contacts, "E1", &[], "E5").expect("planned");
        apply(&mut session, &wire.edit);
        let (layout, contacts) = now(&session);

        let torn = plan_duplicate(&session, &layout, &contacts, "B1:E4", "B11", &mut ids)
            .map(|p| p.lines)
            .expect_err("R2 and W1 leave B1:E4");
        assert!(torn.contains("has a lead outside B1:E4"), "{torn}");

        let planned = plan_duplicate(&session, &layout, &contacts, "B1:E7", "B11", &mut ids)
            .expect("planned");
        apply(&mut session, &planned.edit);
        let (layout, contacts) = now(&session);
        for (part, pin, hole) in [
            ("R3", "1", "B11"),
            ("R3", "2", "B14"),
            ("R4", "1", "C14"),
            ("R4", "2", "C17"),
        ] {
            assert_eq!(contacts.socket_of(part, pin), Some(hole), "{part}.{pin}");
        }
        assert!(layout.jumper_parts().contains("W2"));
        assert_eq!(contacts.ends_of("W2").expect("two ends"), ["E11", "E15"]);
        // The copy is a circuit of its own, read off the table by hand.
        assert_eq!(
            conductors(&session),
            BTreeSet::from([
                set(&["J1.1", "R1.1"]),
                set(&["J1.2", "R1.2", "R2.1"]),
                set(&["J1.3", "R2.2"]),
                set(&["R3.1"]),
                set(&["R3.2", "R4.1"]),
                set(&["R4.2"]),
            ])
        );
        // Each copy is a symbol of the same library part and value, with a model selection.
        let file = format!("electronics/{}", crate::driver::ailuros_project::circuit::sheet(&session).unwrap().root());
        let sheet = lince_ecad::kicad::sheet::SheetFile::parse(
            &file,
            session.bytes_of(&file).expect("staged"),
        )
        .expect("reads");
        for reference in ["R3", "R4"] {
            let symbol = sheet
                .symbols()
                .iter()
                .find(|s| s.reference == reference)
                .unwrap_or_else(|| panic!("{reference} is drawn"));
            assert_eq!(
                (symbol.lib_id.as_str(), symbol.value.as_str()),
                ("Ailuros:R_TH", "10k")
            );
        }
        let (_, chosen) =
            crate::driver::experiment::view::live::selections(&session).expect("reads");
        assert_eq!(chosen.len(), 4, "R1, R2, R3 and R4");
        // Undo takes the whole duplicate back.
        session.undo().expect("undoes");
        assert_eq!(
            conductors(&session),
            divider_nets(),
            "the original, with W1 joining nothing new"
        );
    }

    /// A part's lead is wiring too: Pick up lead moves R1.2 from B4 to B7 through [`plan_move`],
    /// and Lift lead takes J1.3 off the board, the part and its sheet kept. A jumper end is not a
    /// lead: [`lead_at`] names the wire instead.
    #[test]
    fn a_lead_is_moved_and_lifted_and_a_wire_end_is_not_a_lead() {
        let (mut session, _) = seated();
        let (layout, contacts) = now(&session);
        assert_eq!(
            lead_at(&layout, &contacts, "B4"),
            Ok(("R1".to_owned(), "2".to_owned()))
        );
        assert_eq!(
            lead_at(&layout, &contacts, "D5"),
            Err("D5 holds no lead".to_owned())
        );
        let moved = plan_move(&layout, &contacts, "R1", "2", "B7").expect("planned");
        apply(&mut session, &moved.edit);
        assert_eq!(
            conductors(&session),
            BTreeSet::from([
                set(&["J1.1", "R1.1"]),
                set(&["J1.2", "R2.1"]),
                set(&["J1.3", "R1.2", "R2.2"]),
            ])
        );

        let (layout, contacts) = now(&session);
        let lifted = plan_lift(&layout, &contacts, "A7").expect("planned");
        assert_eq!(lifted.lines[0], "J1.3 lifted from A7");
        assert!(
            lifted.lines[1..]
                .iter()
                .any(|line| line.starts_with("no longer one conductor: J1.3")),
            "{:?}",
            lifted.lines
        );
        apply(&mut session, &lifted.edit);
        let (layout, contacts) = now(&session);
        assert_eq!(contacts.socket_of("J1", "3"), None);
        assert_eq!(
            conductors(&session),
            BTreeSet::from([
                set(&["J1.1", "R1.1"]),
                set(&["J1.2", "R2.1"]),
                set(&["R1.2", "R2.2"]),
            ])
        );

        let wire = plan_new(&layout, &contacts, "D1", &[], "D4").expect("planned");
        apply(&mut session, &wire.edit);
        let (layout, contacts) = now(&session);
        let refused = lead_at(&layout, &contacts, "D1").expect_err("a wire end");
        assert!(refused.contains("wire W1"), "{refused}");
        assert!(plan_lift(&layout, &contacts, "D1").is_err());
    }
}
