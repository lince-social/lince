//! One library part staged on the bench, previewed lead by lead, then inserted (Workbench, the
//! third "Start with a blank bench" checkbox).
//!
//! **A stage is a part, its first hole, a turn and a flip.** The first hole takes the part's first
//! lead: the terminal with the lowest pin number. Every other lead goes where the footprint puts
//! it relative to that lead, turned and flipped with the convention `lince_ecad` seats a package
//! by (a reflection across the local x axis, then a quarter turn counter-clockwise). The bench
//! derives its rigid seat the same way (`circuit::derive_prototype`), so what the preview shows is
//! the seat the prototype reads back.
//!
//! **A flip is valid only where a through-hole part can be turned over.** Turned over on a board,
//! a package keeps its leads in their holes only when its lead pattern is its own mirror image,
//! which is the case for leads in one horizontal, vertical or diagonal line. Any other flip would
//! point the leads away from the board, so it is refused, and a valid flip says which turn it
//! equals.
//!
//! **Each lead is checked before anything is written:**
//! - *incompatible*: a surface land (no hole goes through it), no hole at the lead's position, a
//!   socket breakout post (jumper ends only), or a hole on another surface than the first lead's;
//! - *blocked*: a hole another lead already occupies;
//! - a warning, not a refusal: two leads in one conductive group, which shorts them.
//!
//! **Inserting stages a symbol and a physical placement together**, as one guarded change set: a
//! new symbol instance of each unit on the root sheet, a guarded Seat of it ([`seat_command`],
//! naming the symbol by the UUID just minted for it) that writes one contact row per lead, the
//! occurrence's port records (02: a placement key of its own, one port per symbol pin, each
//! bound to its sheet instance, symbol and pin), and, when the symbol links a behavior model, the
//! model selection of the new occurrence, its model ports keyed by occurrence port and resolved
//! through those records. The sheet and the bench stay independent: where the symbol sits on the
//! sheet says nothing about the board.
//!
//! **Seating a part the sheet already draws writes no symbol** ([`seating`]): a reference drawn
//! with the sheet tools (J1, R1, …) is posed and previewed the same way, then seated as a guarded
//! Seat ([`seat_command`]) that the bench's prototype accepts and writes as one contact row per
//! lead, with its port records bound to the symbol pins the sheet already holds,
//! with the model selection insertion writes when the symbol links a behavior model.
//! A reference the sheet does not hold, or one already seated, is refused whole.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::bench::{
    Command, Contacts, LayoutDoc, Occurrence, SheetEdit, Surface, SymbolChoice,
};
use lince_ailuros_project::bindings::{Association, Change};
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::{Edit, Session};
use lince_ailuros_project::sources::ModelSelection;
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::{ProjectSheet, SheetPart};
use lince_ecad::kicad::component::{local_part, local_terminal};
use lince_ecad::kicad::sheet::SheetFile;
use lince_ecad::{Id, Part, Point, Role, Terminal};

use super::libraries::{Candidate, role_name};
use super::protoboard::mm;
use crate::driver::ailuros_project::circuit::kicad_files;

/// Where a new symbol's first unit sits on the sheet, nm: one row of 50.8 mm (2 in).
const SHEET_ROW_NM: i64 = 50_800_000;
/// The sheet grid, nm: 2.54 mm (0.1 in).
const SHEET_GRID_NM: i64 = 2_540_000;
/// Clear sheet between a new symbol and anything already drawn, nm.
const SHEET_GAP_NM: i64 = 10_160_000;
/// The root sheet's instance path, as the flattened sheet names it.
const ROOT_PATH: &str = "/";

/// How the staged part is posed: its first lead's hole, its quarter turns and whether it is
/// turned over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pose {
    pub(crate) first: String,
    pub(crate) quarter_turns: u8,
    pub(crate) flipped: bool,
}

/// What one lead finds where it would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    Free,
    /// Another lead holds the hole: its `part.pin`.
    Blocked(String),
    /// The lead cannot go there at all, and why.
    Incompatible(String),
}

/// One lead of the staged part.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lead {
    /// The symbol pin number the contact table records.
    pub(crate) pin: String,
    pub(crate) pad: String,
    /// The pin's function.
    pub(crate) label: String,
    pub(crate) role: Role,
    /// Whether it is the part's first lead: pin 1, the polarity mark.
    pub(crate) first: bool,
    /// Its position on the board, nm.
    pub(crate) at: Point,
    /// The hole there, if the board has one.
    pub(crate) hole: Option<String>,
    pub(crate) seat: Seat,
}

/// Every lead of a pose, and what would stop it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Preview {
    pub(crate) leads: Vec<Lead>,
    /// Pose-wide refusals: no such first hole, an invalid flip.
    pub(crate) refusals: Vec<String>,
    /// Conductors two or more leads would share: shorted, allowed, said.
    pub(crate) shorted: Vec<String>,
}

impl Preview {
    /// Whether every lead has a free, compatible hole and nothing refuses the pose.
    pub(crate) fn ready(&self) -> bool {
        self.refusals.is_empty() && self.leads.iter().all(|l| l.seat == Seat::Free)
    }

    /// What stops the insertion, lead by lead, in words.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut out = self.refusals.clone();
        for lead in &self.leads {
            match &lead.seat {
                Seat::Free => {}
                Seat::Blocked(by) => out.push(format!(
                    "pin {} → {} is blocked: {by} is there",
                    lead.pin,
                    lead.hole.as_deref().unwrap_or("?")
                )),
                Seat::Incompatible(why) => {
                    out.push(format!("pin {} is incompatible: {why}", lead.pin))
                }
            }
        }
        out
    }
}

/// A pin number in natural order: `2` before `10`, a number before a name.
fn natural(pin: &str) -> (u8, u64, String) {
    match pin.parse::<u64>() {
        Ok(n) => (0, n, String::new()),
        Err(_) => (1, 0, pin.to_owned()),
    }
}

/// The leads of `part` in pin order, the first one first. A lead the contact table cannot record
/// is refused by name: an unused contact (it has no pin to record) and a terminal with more than
/// one package contact (the table records one hole per pin).
pub(crate) fn leads_of(part: &Part) -> Result<Vec<(Id, &Terminal)>, String> {
    let mut leads: Vec<(Id, &Terminal)> = part.terminals.iter().map(|(&id, t)| (id, t)).collect();
    if leads.is_empty() {
        return Err(format!("{} has no terminal to insert", part.symbol));
    }
    for (_, t) in &leads {
        if t.pin.trim().is_empty() {
            return Err(format!(
                "pad {} is an unused contact with no symbol pin: the contact table records a \
                 lead by its pin, so this package cannot be inserted yet",
                t.pad
            ));
        }
        if !t.extra.is_empty() {
            return Err(format!(
                "pin {} lands on {} package contacts: the contact table records one hole per pin",
                t.pin,
                t.extra.len() + 1
            ));
        }
    }
    leads.sort_by_key(|(_, t)| natural(&t.pin));
    Ok(leads)
}

/// `p` reflected across the local x axis when `mirrored`, then turned `quarter_turns` quarter
/// turns counter-clockwise: `lince_ecad`'s own placement transform, exact in integers.
pub(crate) fn turn(p: Point, quarter_turns: u8, mirrored: bool) -> Point {
    let [x, y] = if mirrored { [p[0], -p[1]] } else { p };
    match quarter_turns % 4 {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        _ => [y, -x],
    }
}

/// Each lead's offset from the first lead, in the footprint frame.
fn relative(leads: &[(Id, &Terminal)]) -> Vec<Point> {
    let anchor = leads[0].1.offset;
    leads
        .iter()
        .map(|(_, t)| [t.offset[0] - anchor[0], t.offset[1] - anchor[1]])
        .collect()
}

/// The quarter turn a flip of `part` equals, when turning it over keeps every lead in a hole a
/// turn would also reach: `None` when the flip is not valid for this package.
pub(crate) fn flip_equals(part: &Part) -> Option<u8> {
    let leads = leads_of(part).ok()?;
    let offsets = relative(&leads);
    (0..4u8).find(|&q| {
        offsets
            .iter()
            .all(|&r| turn(r, 0, true) == turn(r, q, false))
    })
}

fn surface_name(surface: Surface) -> &'static str {
    match surface {
        Surface::Breadboard => "breadboard",
        Surface::Socket => "socket",
        Surface::SocketPost => "socket breakout post",
        Surface::Perfboard => "perfboard",
    }
}

/// Every lead of `part` posed by `pose` on `layout`, checked against the contact table.
pub(crate) fn preview(
    layout: &LayoutDoc,
    contacts: &Contacts,
    part: &Part,
    pose: &Pose,
) -> Result<Preview, String> {
    let leads = leads_of(part)?;
    let mut refusals = Vec::new();
    let Some(anchor) = layout.holes.get(&pose.first) else {
        return Ok(Preview {
            leads: Vec::new(),
            refusals: vec![format!("the board has no hole {}", pose.first)],
            shorted: Vec::new(),
        });
    };
    if pose.flipped && flip_equals(part).is_none() {
        refusals.push(format!(
            "{} cannot be turned over: its leads are not in one line, so a flipped package would \
             point them away from the board",
            part.symbol
        ));
    }
    let by_place: BTreeMap<[i64; 2], &String> =
        layout.holes.iter().map(|(name, h)| (h.at, name)).collect();
    let occupied = contacts.occupied();
    let offsets = relative(&leads);
    let mut out = Vec::with_capacity(leads.len());
    for (index, ((_, t), r)) in leads.iter().zip(offsets).enumerate() {
        let d = turn(r, pose.quarter_turns, pose.flipped);
        let at = [anchor.at[0] + d[0], anchor.at[1] + d[1]];
        let hole = by_place.get(&at).map(|name| (*name).clone());
        let seat = if !t.hole().through() {
            Seat::Incompatible(format!(
                "pad {} is a surface land: only a through-hole lead goes into a hole",
                t.pad
            ))
        } else {
            match &hole {
                None => Seat::Incompatible(format!(
                    "the board has no hole at ({}, {})",
                    mm(at[0]),
                    mm(at[1])
                )),
                Some(name) => {
                    let surface = layout.holes[name].surface;
                    if surface == Surface::SocketPost {
                        Seat::Incompatible(format!(
                            "{name} is a socket breakout post, which takes jumper ends only"
                        ))
                    } else if surface != anchor.surface {
                        Seat::Incompatible(format!(
                            "{name} is on the {} while {} is on the {}: one package seats on one \
                             surface",
                            surface_name(surface),
                            pose.first,
                            surface_name(anchor.surface)
                        ))
                    } else if let Some(by) = occupied.get(name.as_str()) {
                        Seat::Blocked(by.clone())
                    } else {
                        Seat::Free
                    }
                }
            }
        };
        out.push(Lead {
            pin: t.pin.clone(),
            pad: t.pad.clone(),
            label: t.label.clone(),
            role: t.role.clone(),
            first: index == 0,
            at,
            hole,
            seat,
        });
    }
    let conductors = layout.conductors(Some(contacts));
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for lead in &out {
        if let Some(hole) = &lead.hole
            && let Some(&group) = conductors.get(hole.as_str())
        {
            groups.entry(group).or_default().push(&lead.pin);
        }
    }
    let shorted = groups
        .into_iter()
        .filter(|(_, pins)| pins.len() > 1)
        .map(|(group, pins)| {
            format!(
                "pins {} share conductor {group}: the part would be shorted",
                pins.join(" and ")
            )
        })
        .collect();
    Ok(Preview {
        leads: out,
        refusals,
        shorted,
    })
}

/// Which way the part goes in: its first lead, and its pin roles when they differ.
pub(crate) fn polarity(preview: &Preview) -> String {
    let Some(first) = preview.leads.first() else {
        return "no lead to orient".to_owned();
    };
    let polarized = preview.leads.iter().any(|l| l.role != Role::Passive);
    let each = preview
        .leads
        .iter()
        .map(|l| {
            format!(
                "pin {}{} ({}) → {}",
                l.pin,
                if l.label.is_empty() || l.label == "~" {
                    String::new()
                } else {
                    format!(" {}", l.label)
                },
                role_name(&l.role),
                l.hole.as_deref().unwrap_or("no hole")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{} · pin {} (square mark) in {} · {each}",
        if polarized {
            "polarized: its pins state different roles"
        } else {
            "no polarity stated: every pin is passive in the library"
        },
        first.pin,
        first.hole.as_deref().unwrap_or("no hole"),
    )
}

/// The lowest free reference with `prefix`: `J2` when `J1` is taken.
pub(crate) fn next_reference<'a>(prefix: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let used: BTreeSet<u64> = taken
        .filter_map(|r| r.strip_prefix(prefix))
        .filter_map(|n| n.parse::<u64>().ok())
        .collect();
    let n = (1..).find(|n| !used.contains(n)).unwrap_or(1);
    format!("{prefix}{n}")
}

/// `v` rounded up to the sheet grid.
fn on_grid(v: i64) -> i64 {
    v.div_euclid(SHEET_GRID_NM) * SHEET_GRID_NM
        + if v.rem_euclid(SHEET_GRID_NM) == 0 {
            0
        } else {
            SHEET_GRID_NM
        }
}

/// Where each unit of a symbol whose pins reach `reach_nm` from its anchor goes on `sheet`: right
/// of everything already drawn, so no new pin can land on an existing pin, wire, label or junction
/// and join it by accident. The sheet need not carry the definition yet: the codec copies it into
/// `lib_symbols` from the project's library when it places the symbol.
pub(crate) fn sheet_spots(
    sheet: &SheetFile,
    reach_nm: i64,
    units: usize,
    beyond: i64,
) -> Vec<[i64; 2]> {
    // `beyond`: the right edge of what the same change set already places, which the staged
    // sheet does not hold yet.
    let mut right = beyond.max(0);
    for instance in sheet.symbols() {
        right = right.max(instance.at[0]);
        if let Ok(anchors) = sheet.pin_anchors(instance) {
            for (_, at, _) in anchors {
                right = right.max(at[0]);
            }
        }
    }
    for wire in sheet.wires() {
        right = right.max(wire.a[0]).max(wire.b[0]);
    }
    for junction in sheet.junctions() {
        right = right.max(junction.at[0]);
    }
    for label in sheet.labels() {
        right = right.max(label.at[0]);
    }
    for mark in sheet.no_connects() {
        right = right.max(mark.at[0]);
    }
    for sub in sheet.sheets() {
        right = right.max(sub.at[0] + sub.size[0]);
    }
    let first = on_grid(right + reach_nm + SHEET_GAP_NM);
    let step = on_grid(2 * reach_nm + SHEET_GAP_NM);
    (0..units as i64)
        .map(|k| [first + k * step, SHEET_ROW_NM])
        .collect()
}

/// What one insertion writes, and what it reports.
#[derive(Clone, Debug)]
pub(crate) struct Insertion {
    pub(crate) edit: Edit,
    pub(crate) reference: String,
    /// Every lead with its hole, in pin order.
    pub(crate) seated: Vec<(String, String)>,
    /// The right edge of the symbol units it draws on the sheet, nm: where the next placement of
    /// the same change set starts. `0` when it draws none.
    pub(crate) right_nm: i64,
}

/// Build the insertion of `candidate` posed by `pose`: every unit of its symbol on the root
/// sheet, one contact row per lead, one bound port per pin, and its model selection when it links
/// a behavior model. One guarded change set; `Err` says why nothing can be written.
pub(crate) fn insertion(
    session: &Session,
    layout: &LayoutDoc,
    contacts: &Contacts,
    candidate: &Candidate,
    pose: &Pose,
    identities: &mut Identities,
) -> Result<Insertion, String> {
    insertion_beyond(session, layout, contacts, candidate, pose, identities, 0)
}

/// [`insertion`] for one of several placements in one change set: its symbol units are drawn
/// right of `beyond`, the right edge of the placements before it, and `contacts` already holds
/// their leads, so references and seats follow on.
pub(crate) fn insertion_beyond(
    session: &Session,
    layout: &LayoutDoc,
    contacts: &Contacts,
    candidate: &Candidate,
    pose: &Pose,
    identities: &mut Identities,
    beyond: i64,
) -> Result<Insertion, String> {
    let part = candidate
        .part
        .as_ref()
        .map_err(|why| format!("{} cannot be inserted: {why}", candidate.title()))?;
    let preview = preview(layout, contacts, part, pose)?;
    if !preview.ready() {
        return Err(format!(
            "{} was not inserted: {}",
            candidate.name,
            preview.problems().join("; ")
        ));
    }
    let prefix = candidate.prefix.as_deref().ok_or_else(|| {
        format!(
            "{} states no reference prefix in its symbol, so no reference designator can be \
             given to it",
            candidate.lib_id
        )
    })?;
    let project = ProjectSheet::read(&kicad_files(session))
        .map_err(|why| format!("A part needs a root sheet and a bench: {why}"))?;
    let codec_file = project.root().to_owned();
    let sheet = project.at("/").ok_or("Add the root sheet first")?;
    let taken = project.references();
    let reference = next_reference(
        prefix,
        taken.iter().map(String::as_str).chain(contacts.rows().iter().map(|r| r.part.as_str())),
    );
    let spots = sheet_spots(sheet, candidate.reach_nm, candidate.units.len(), beyond);
    let right_nm = spots
        .last()
        .map_or(beyond, |spot| spot[0] + candidate.reach_nm);
    let mut edits = Vec::new();
    // The symbol UUID of each unit placed.
    let mut placed: BTreeMap<u8, String> = BTreeMap::new();
    for (unit, at) in candidate.units.iter().zip(spots) {
        let kicad = SheetEdit::PlaceSymbol {
            file: codec_file.clone(),
            part: reference.clone(),
            symbol: None,
            choice: Some(SymbolChoice {
                lib_id: candidate.lib_id.clone(),
                footprint: (!candidate.footprint.is_empty()).then(|| candidate.footprint.clone()),
                value: candidate.value.clone(),
                unit: *unit,
            }),
            at,
            rotation_mdeg: 0,
        }
        .to_kicad(identities)
        .map_err(|e| format!("the sheet codec refused {reference}: {e}"))?;
        let minted = kicad.change.mints().map(str::to_owned).ok_or_else(|| {
            format!("the sheet codec placed {reference} without minting its symbol identity")
        })?;
        placed.insert(*unit, minted);
        edits.push(Edit::Sheet(kicad));
    }
    // The occurrence's own placement key, minted apart from any symbol: a binding keeps it when
    // the reference is renamed, and a new symbol given a reused reference gets a new one, so it
    // can never inherit the old occurrence's model.
    let occurrence = identities.next();
    // One port per symbol pin, named by its pin number, each bound to the unit it is drawn in
    // (a pin every unit shares, to the first unit): the records `assembly/bindings` keeps per
    // occurrence and port (02).
    let first_unit = placed.values().next().cloned().ok_or_else(|| {
        format!(
            "{} draws no unit, so there is nothing to place",
            candidate.lib_id
        )
    })?;
    let pins: BTreeSet<&str> = part.terminals.values().map(|t| t.pin.as_str()).collect();
    for pin in pins {
        let symbol_uuid = candidate
            .pin_units
            .get(pin)
            .and_then(|&unit| u8::try_from(unit).ok())
            .and_then(|unit| placed.get(&unit))
            .cloned()
            .unwrap_or_else(|| first_unit.clone());
        edits.push(Edit::Binding(Change::Define {
            occurrence: occurrence.clone(),
            port: pin.to_owned(),
        }));
        edits.push(Edit::Binding(Change::Bind {
            occurrence: occurrence.clone(),
            port: pin.to_owned(),
            to: Association::Sheet {
                sheet_path: ROOT_PATH.to_owned(),
                symbol_uuid,
                pin: pin.to_owned(),
            },
        }));
    }
    let seated: Vec<(String, String)> = preview
        .leads
        .iter()
        .filter_map(|l| l.hole.clone().map(|hole| (l.pin.clone(), hole)))
        .collect();
    // The new symbol is drawn earlier in this change set, so the seat names it by the UUID its
    // first unit was minted with: the guard resolves it against the sheet as drawn by then.
    let placed = Occurrence::At {
        sheet_path: ROOT_PATH.to_owned(),
        symbol: first_unit,
    };
    edits.push(Edit::Bench(seat_command(placed, part, pose)?));
    edits.extend(linked_selection(candidate, &occurrence, &BTreeMap::new()));
    Ok(Insertion {
        edit: Edit::Batch(edits),
        reference,
        seated,
        right_nm,
    })
}

/// The model selection of `occurrence` when `candidate`'s symbol links a behavior model: the
/// selection insertion and seating both write, so a part solves the same however it reached the
/// bench. Each model port is associated with the occurrence port of the pin the link maps onto it;
/// the occurrence's binding records resolve that port to its symbol pin.
fn linked_selection(
    candidate: &Candidate,
    occurrence: &str,
    existing: &BTreeMap<String, String>,
) -> Option<Edit> {
    let link = candidate.link.as_ref()?;
    let ports = candidate
        .ports
        .iter()
        .map(|(pin, port)| (port.clone(), existing.get(pin).unwrap_or(pin).clone()))
        .collect();
    Some(Edit::Model {
        occurrence: occurrence.to_owned(),
        selection: ModelSelection {
            occurrence: occurrence.to_owned(),
            variant: candidate.name.clone(),
            interface_revision: link.interface_revision.clone(),
            model: link.model.clone(),
            model_revision: link.revision.clone(),
            file: link.file.clone(),
            digest: link.digest.clone(),
            ports,
            overrides: BTreeMap::new(),
        },
    })
}

/// The part the sheet draws as `reference`, and what its symbol and footprint import as from
/// the project's own library: what [`seating`] seats. Refused by name when the sheet holds no such
/// reference, holds it at more than one sheet instance (a contact row names a reference alone), or
/// its package does not import.
pub(crate) fn drawn_part(session: &Session, reference: &str) -> Result<(SheetPart, Part), String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Err("Type the reference of a part the sheet draws, such as R1.".to_owned());
    }
    let files = kicad_files(session);
    let mut drawn: Vec<SheetPart> = ProjectSheet::read(&files)?
        .parts()?
        .into_iter()
        .filter(|p| p.reference == reference)
        .collect();
    let one = match drawn.len() {
        0 => {
            return Err(format!(
                "the sheet holds no {reference}: draw it with Place symbol, or insert a library \
                 part with Insert part"
            ));
        }
        1 => drawn.remove(0),
        n => {
            return Err(format!(
                "{reference} is drawn at {n} sheet instances, and a contact row names a reference \
                 alone: give each instance a reference of its own first"
            ));
        }
    };
    let part = local_part(&files, &one.symbol, &one.footprint)
        .map_err(|why| format!("{reference} cannot be seated: {why}"))?;
    Ok((one, part))
}

/// Build the seating of `reference`, a part the sheet already draws, posed by `pose`: one contact
/// row per lead, one bound port per pin on the occurrence its sheet pins are already bound to, or
/// on a new one, and, when its symbol links a behavior model, the same model selection insertion
/// writes. No symbol is placed. One guarded change set; `Err` says why nothing can be
/// written: no such part on the sheet, a part already seated, a blocked or incompatible lead, or a
/// sheet pin bound elsewhere.
pub(crate) fn seating(
    session: &Session,
    layout: &LayoutDoc,
    contacts: &Contacts,
    reference: &str,
    pose: &Pose,
    identities: &mut Identities,
) -> Result<Insertion, String> {
    let (drawn, part) = drawn_part(session, reference)?;
    let reference = drawn.reference.clone();
    let holding: Vec<String> = contacts
        .rows()
        .iter()
        .filter(|r| r.part == reference)
        .map(|r| format!("pin {} in {}", r.pin, r.socket))
        .collect();
    if !holding.is_empty() {
        return Err(format!(
            "{reference} is already seated ({}): it was not seated again",
            holding.join(", ")
        ));
    }
    let preview = preview(layout, contacts, &part, pose)?;
    if !preview.ready() {
        return Err(format!(
            "{reference} was not seated: {}",
            preview.problems().join("; ")
        ));
    }
    // The occurrence: the one this part's sheet pins are already bound to (a part seated before
    // and taken off keeps its key, and so its model), else a new placement key.
    let bound = crate::driver::experiment::view::live::bindings_of(session)?;
    let owners: BTreeSet<&str> = bound
        .records()
        .filter(|b| b.belongs_to(&drawn) && !b.signal(session.scene()))
        .map(|b| b.occurrence.as_str())
        .collect();
    let occurrence = match owners.len() {
        0 => identities.next(),
        1 => owners.first().map(|o| (*o).to_owned()).unwrap_or_default(),
        _ => {
            return Err(format!(
                "{reference}'s sheet pins are bound to {} occurrences ({}): one part is one \
                 occurrence, so nothing was seated",
                owners.len(),
                owners.iter().copied().collect::<Vec<_>>().join(", ")
            ));
        }
    };
    let mut edits = Vec::new();
    let pins: BTreeSet<&str> = part.terminals.values().map(|t| t.pin.as_str()).collect();
    let mut existing = BTreeMap::new();
    for pin in pins {
        let id = drawn.pins.get(pin).ok_or_else(|| {
            format!(
                "{reference} pin {pin} is in no unit the sheet draws: place that unit first, so \
                 the lead has a sheet pin to bind"
            )
        })?;
        // A connector can already name pin 2 "sense". Preserve that
        // port and use it for the model instead of creating a numeric alias.
        let mut named = bound.records().filter(|b| {
            b.occurrence == occurrence && b.sheet_pin().as_ref() == Some(id) && !b.signal(session.scene())
        });
        if let Some(binding) = named.next() {
            if named.next().is_some() {
                return Err(format!("{reference} pin {pin} has several physical bindings. Keep one before seating."));
            }
            existing.insert(pin.to_owned(), binding.port.clone());
            continue;
        }
        match bound.get(&occurrence, pin) {
            Some(b) if b.has_sheet() => {
                if b.sheet_pin().as_ref() != Some(id) {
                    return Err(format!(
                        "{occurrence}.{pin} is bound to another sheet pin than {reference} pin \
                         {pin}: unbind it first"
                    ));
                }
                continue;
            }
            Some(_) => {}
            None => edits.push(Edit::Binding(Change::Define {
                occurrence: occurrence.clone(),
                port: pin.to_owned(),
            })),
        }
        edits.push(Edit::Binding(Change::Bind {
            occurrence: occurrence.clone(),
            port: pin.to_owned(),
            to: Association::Sheet {
                sheet_path: id.path.clone(),
                symbol_uuid: id.symbol.clone(),
                pin: pin.to_owned(),
            },
        }));
    }
    // The model selection insertion would write for the same symbol, unless the occurrence (seated
    // before and taken off) already has one, which may carry the builder's own overrides.
    let libraries = super::libraries::collect(session);
    if let Some(candidate) = libraries
        .parts
        .iter()
        .find(|c| c.lib_id == drawn.symbol && c.link.is_some())
    {
        let (_, chosen) = crate::driver::experiment::view::live::selections(session)?;
        if !chosen.iter().any(|s| s.occurrence == occurrence) {
            edits.extend(linked_selection(candidate, &occurrence, &existing));
        }
    }
    let seated: Vec<(String, String)> = preview
        .leads
        .iter()
        .filter_map(|l| l.hole.clone().map(|hole| (l.pin.clone(), hole)))
        .collect();
    // The seat itself is accepted on the bench's prototype, the guard, which writes one contact
    // row per lead where the pose puts it: the rows the preview showed.
    edits.push(Edit::Bench(seat_command(sheet_instance(&drawn)?, &part, pose)?));
    Ok(Insertion {
        edit: Edit::Batch(edits),
        reference,
        seated,
        right_nm: 0,
    })
}

pub(super) fn sheet_instance(drawn: &SheetPart) -> Result<Occurrence, String> {
    let first = drawn.pins.values().next()
        .ok_or_else(|| format!("{} draws no pin to seat", drawn.reference))?;
    Ok(Occurrence::At { sheet_path: first.path.clone(), symbol: first.symbol.clone() })
}

/// The guarded Seat of the occurrence (any of its units' UUIDs on its sheet path), posed
/// by `pose`: its first lead anchored in the pose's first hole, and the pose's turn. It names the
/// occurrence by symbol UUID, which a new symbol drawn in the same change set does not shift, and
/// the anchor by pin number. A valid flip is the turn it equals ([`flip_equals`]), since a lead
/// pattern that can be turned over is its own mirror image.
pub(crate) fn seat_command(occurrence: Occurrence, part: &Part, pose: &Pose) -> Result<Command, String> {
    let (anchor_pin, anchor_hole, quarter_turns) = posed(part, pose)?;
    Ok(Command::Seat {
        occurrence,
        anchor_pin,
        anchor_hole,
        quarter_turns,
    })
}

/// The staging of the same placement ([`seat_command`]): held on the prototype, previewed, not
/// written.
pub(crate) fn staging_command(occurrence: Occurrence, part: &Part, pose: &Pose) -> Result<Command, String> {
    let (anchor_pin, anchor_hole, quarter_turns) = posed(part, pose)?;
    Ok(Command::Provisional {
        occurrence,
        anchor_pin,
        anchor_hole,
        quarter_turns,
    })
}

/// `pose` as the prototype states a seat: the first lead's pin, its hole and the quarter turn.
fn posed(part: &Part, pose: &Pose) -> Result<(String, String, u8), String> {
    let anchor_pin = leads_of(part)?[0].1.pin.clone();
    let flip = if pose.flipped {
        flip_equals(part).ok_or("this package cannot be turned over and stay in its holes")?
    } else {
        0
    };
    Ok((
        anchor_pin,
        pose.first.clone(),
        (pose.quarter_turns + flip) % 4,
    ))
}

/// The bench holes of the terminal the selection names, a sheet pin, an occurrence port (the
/// sheet pin its binding names) or a board pad, with the line that names the terminal. `Ok(None)` when the selection names no terminal.
pub(crate) fn terminal_holes(
    session: &Session,
    selected: &ObjectKey,
) -> Result<Option<(Vec<String>, String)>, String> {
    let files = kicad_files(session);
    let parts = || -> Result<_, String> { ProjectSheet::read(&files)?.parts() };
    let (part, number) = match selected {
        ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin,
        } => {
            let drawing = ProjectSheet::read(&files)?;
            let Some(id) = drawing.placed_pin(&lince_ecad::kicad::sheet::PinId {
                path: sheet_path.clone(),
                symbol: symbol.clone(),
                number: pin.clone(),
            }) else {
                return Ok(None);
            };
            let Some(part) = drawing.parts()?.into_iter().find(|p| p.pins.get(pin) == Some(id)) else {
                return Ok(None);
            };
            (part, pin.clone())
        }
        // An occurrence port: the sheet pin its binding names.
        ObjectKey::Port { occurrence, port } => {
            let bound = crate::driver::experiment::view::live::bindings_of(session)?;
            let Some(pin) = bound.get(occurrence, port).and_then(|b| b.sheet_pin())
            else {
                return Ok(None);
            };
            let Some(part) = parts()?
                .into_iter()
                .find(|p| p.pins.get(&pin.number) == Some(&pin))
            else {
                return Ok(None);
            };
            (part, pin.number)
        }
        ObjectKey::BoardPad {
            board,
            footprint,
            pad,
        } => {
            let bytes = session
                .bytes_of(board)
                .ok_or_else(|| format!("{board} is not staged"))?;
            let parsed = BoardFile::parse(board, bytes)?;
            let placement = parsed
                .placement(footprint)
                .ok_or_else(|| format!("{board} has no placement {footprint}"))?;
            let reference = placement
                .reference()
                .ok_or_else(|| format!("placement {footprint} has no reference"))?
                .to_owned();
            let Some(part) = parts()?.into_iter().find(|p| p.reference == reference) else {
                return Ok(None);
            };
            (part, pad.clone())
        }
        _ => return Ok(None),
    };
    let terminal = local_terminal(&files, &part.symbol, &number)?.ok_or_else(|| {
        format!(
            "{} {} has no terminal {number}",
            part.reference, part.symbol
        )
    })?;
    let contacts = super::protoboard::contacts_of(session)?;
    let holes: Vec<String> = contacts
        .rows()
        .iter()
        .filter(|r| r.part == part.reference && terminal.pins.contains(&r.pin))
        .map(|r| r.socket.clone())
        .collect();
    let line = if holes.is_empty() {
        format!(
            "{} {} · no lead on the bench",
            part.reference,
            terminal.line()
        )
    } else {
        format!(
            "{} {} · lead in {}",
            part.reference,
            terminal.line(),
            holes.join(", ")
        )
    };
    Ok(Some((holes, line)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::driver::ailuros_project::bench::libraries::collect;
    use crate::driver::ailuros_project::bench::protoboard::{
        Change, board_of, contacts_of, propose,
    };
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::bindings::{self, Binding, Bindings};
    use lince_ailuros_project::objects::Discipline;

    /// The divider the plan publishes, opened as a builder opens it.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );
    const MM: i64 = 1_000_000;

    fn apply(session: &mut Session, edit: &Edit) {
        let preview = session.preview(edit).expect("it previews");
        session.apply(preview).expect("it applies");
    }

    /// The published divider with the offered board laid under its contact table, as `Use offered
    /// board` lays it, and the bench writer this Castle installs on every session it opens.
    pub(crate) fn divider() -> Session {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        session.install_writer(Discipline::Bench, super::super::writer);
        session.install_writer(Discipline::Assembly, bindings::writer);
        let (_, bytes) = propose(&session, &Change::Offered).expect("the offered board");
        apply(
            &mut session,
            &Edit::Source {
                path: "bench/layout.json".to_owned(),
                bytes,
            },
        );
        session
    }

    /// Every binding record the session holds: the single file, then `assembly/bindings/`.
    fn bindings(session: &Session) -> Vec<Binding> {
        let mut out: Vec<Binding> = Bindings::read_one(
            session
                .bytes_of("assembly/bindings.json")
                .expect("the single file"),
        )
        .expect("it reads")
        .records()
        .cloned()
        .collect();
        let dir: BTreeMap<String, Vec<u8>> = session
            .sources()
            .iter()
            .filter(|(path, _)| path.starts_with("assembly/bindings/"))
            .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
            .collect();
        out.extend(
            Bindings::read_dir(&dir)
                .expect("the directory reads")
                .records()
                .cloned(),
        );
        out
    }

    fn candidate(session: &Session, name: &str) -> Candidate {
        collect(session)
            .parts
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("the example's library holds {name}"))
    }

    fn pose(first: &str, quarter_turns: u8, flipped: bool) -> Pose {
        Pose {
            first: first.to_owned(),
            quarter_turns,
            flipped,
        }
    }

    fn holes(p: &Preview) -> Vec<Option<&str>> {
        p.leads.iter().map(|l| l.hole.as_deref()).collect()
    }

    /// J1_Test's pads sit at (0, 0), (0, 2.54) and (0, 5.08) mm. On the offered board the numbers
    /// run along x and the letters along y, each number's A–E one strip, with A at y = 7.62 mm
    /// (two rails, one empty line) and number n at x = (n − 1) · 2.54 mm.
    #[test]
    fn every_lead_is_previewed_where_the_footprint_puts_it() {
        let session = divider();
        let layout = board_of(&session).expect("reads").expect("a board");
        let contacts = contacts_of(&session).expect("reads");
        let j1 = candidate(&session, "J1_Test");
        let part = j1.part.as_ref().expect("J1_Test imports");

        // Unturned the column of pads goes down the letters: one strip, so shorted, said, allowed.
        let p = preview(&layout, &contacts, part, &pose("A10", 0, false)).expect("previews");
        assert_eq!(holes(&p), [Some("A10"), Some("B10"), Some("C10")]);
        assert!(p.leads.iter().all(|l| l.seat == Seat::Free));
        assert_eq!(
            p.shorted,
            ["pins 1 and 2 and 3 share conductor row 10 A-E: the part would be shorted"]
        );
        assert!(p.ready());
        assert!(p.leads[0].first && !p.leads[1].first);

        // Three quarter turns: (x, y) → (y, −x), so +2.54 mm in y becomes +2.54 mm in x.
        let p = preview(&layout, &contacts, part, &pose("A10", 3, false)).expect("previews");
        assert_eq!(holes(&p), [Some("A10"), Some("A11"), Some("A12")]);
        assert_eq!(p.leads[2].at, [11 * 2_540_000, 7_620_000]);
        assert!(p.shorted.is_empty() && p.ready());

        // One quarter turn goes the other way.
        let p = preview(&layout, &contacts, part, &pose("A10", 1, false)).expect("previews");
        assert_eq!(holes(&p), [Some("A10"), Some("A9"), Some("A8")]);
    }

    #[test]
    fn a_blocked_or_incompatible_seat_is_named_before_anything_is_written() {
        let session = divider();
        let layout = board_of(&session).expect("reads").expect("a board");
        let contacts = contacts_of(&session).expect("reads");
        let j1 = candidate(&session, "J1_Test");
        let part = j1.part.as_ref().expect("J1_Test imports");

        // The example's own J1 holds A1–A3.
        let p = preview(&layout, &contacts, part, &pose("A1", 3, false)).expect("previews");
        assert_eq!(p.leads[0].seat, Seat::Blocked("J1.1".to_owned()));
        assert_eq!(p.leads[2].seat, Seat::Blocked("J1.3".to_owned()));
        assert!(!p.ready());
        assert!(p.problems()[0].contains("pin 1 → A1 is blocked: J1.1 is there"));

        // From A29 the third lead would be number 31, which the board does not have.
        let p = preview(&layout, &contacts, part, &pose("A29", 3, false)).expect("previews");
        assert_eq!(holes(&p), [Some("A29"), Some("A30"), None]);
        assert_eq!(
            p.leads[2].seat,
            Seat::Incompatible("the board has no hole at (76.2 mm, 7.62 mm)".to_owned())
        );

        // R_Test's pads are surface lands: no lead of it goes into a hole.
        let r = candidate(&session, "R_Test");
        let p = preview(
            &layout,
            &contacts,
            r.part.as_ref().expect("R_Test imports"),
            &pose("A20", 0, false),
        )
        .expect("previews");
        assert!(p.leads.iter().all(|l| matches!(
            &l.seat,
            Seat::Incompatible(why) if why.contains("surface land")
        )));

        // A hole that is not on the board.
        let p = preview(&layout, &contacts, part, &pose("Z99", 0, false)).expect("previews");
        assert_eq!(p.refusals, ["the board has no hole Z99"]);
    }

    #[test]
    fn a_flip_is_valid_only_for_leads_in_one_line() {
        let session = divider();
        let layout = board_of(&session).expect("reads").expect("a board");
        let contacts = contacts_of(&session).expect("reads");
        let j1 = candidate(&session, "J1_Test");
        let part = j1.part.as_ref().expect("J1_Test imports");
        // (0, 2.54) reflected is (0, −2.54), which two quarter turns also give.
        assert_eq!(flip_equals(part), Some(2));
        let flipped = preview(&layout, &contacts, part, &pose("A10", 3, true)).expect("previews");
        let turned = preview(&layout, &contacts, part, &pose("A10", 1, false)).expect("previews");
        assert_eq!(holes(&flipped), holes(&turned));
        assert!(flipped.refusals.is_empty());

        // An L of three through-hole leads: reflected, (0, 2.54) goes to (0, −2.54) while
        // (2.54, 0) stays, and no quarter turn does both.
        let lead = |pin: &str, at: Point| Terminal {
            label: pin.to_owned(),
            pin: pin.to_owned(),
            pad: pin.to_owned(),
            pins: vec![pin.to_owned()],
            offset: at,
            hole: lince_ecad::Hole::Round { diameter: MM },
            ..Terminal::default()
        };
        let ell = Part {
            library: "Test:L".to_owned(),
            version: "1".to_owned(),
            symbol: "Test:L".to_owned(),
            footprint: "Test:L".to_owned(),
            license: "MIT".to_owned(),
            terminals: BTreeMap::from([
                (1, lead("1", [0, 0])),
                (2, lead("2", [2_540_000, 0])),
                (3, lead("3", [0, 2_540_000])),
            ]),
        };
        assert_eq!(flip_equals(&ell), None);
        let p = preview(&layout, &contacts, &ell, &pose("A10", 0, true)).expect("previews");
        assert!(!p.ready());
        assert!(p.refusals[0].contains("cannot be turned over"));
    }

    #[test]
    fn the_next_free_reference_fills_the_lowest_gap() {
        assert_eq!(next_reference("J", ["J1", "R1", "J3"].into_iter()), "J2");
        assert_eq!(next_reference("R", ["R1", "R2"].into_iter()), "R3");
        assert_eq!(next_reference("U", std::iter::empty()), "U1");
    }

    /// The example sheet's rightmost item is at x = 101.6 mm (R1, R2 and their wires). J1_Test's
    /// pins reach 7.62 mm from its origin, and the gap is 10.16 mm: 119.38 mm, which is 47 grid
    /// steps of 2.54 mm exactly.
    #[test]
    fn an_insertion_stages_the_symbol_and_the_leads_together() {
        let mut session = divider();
        let j1 = candidate(&session, "J1_Test");
        let mut identities = Identities::seeded("ailuros-divider");
        let mut insert = |session: &mut Session, first: &str| {
            let layout = board_of(session).expect("reads").expect("a board");
            let contacts = contacts_of(session).expect("reads");
            let ins = insertion(
                session,
                &layout,
                &contacts,
                &j1,
                &pose(first, 3, false),
                &mut identities,
            )
            .expect("J1_Test inserts");
            apply(session, &ins.edit);
            ins
        };
        let first = insert(&mut session, "A10");
        assert_eq!(first.reference, "J2");
        assert_eq!(
            first.seated,
            [("1", "A10"), ("2", "A11"), ("3", "A12")].map(|(p, h)| (p.to_owned(), h.to_owned()))
        );
        let contacts = contacts_of(&session).expect("reads");
        for (pin, hole) in [("1", "A10"), ("2", "A11"), ("3", "A12")] {
            assert_eq!(contacts.socket_of("J2", pin), Some(hole));
        }
        let file = format!("electronics/{}", ProjectSheet::read(&kicad_files(&session)).unwrap().root());
        let sheet =
            SheetFile::parse(&file, session.bytes_of(&file).expect("staged")).expect("reads");
        let j2 = sheet
            .symbols()
            .iter()
            .find(|s| s.reference == "J2")
            .expect("J2 is on the sheet");
        assert_eq!(j2.lib_id, "Ailuros:J1_Test");
        assert_eq!(j2.footprint.as_deref(), Some("Ailuros:J1_Test"));
        assert_eq!(j2.at, [119_380_000, 50_800_000]);
        // No pin of J2 lands on anything already drawn.
        let mut drawn: BTreeSet<Point> = BTreeSet::new();
        for s in sheet.symbols().iter().filter(|s| s.reference != "J2") {
            for (_, at, _) in sheet.pin_anchors(s).expect("anchors") {
                drawn.insert(at);
            }
        }
        for wire in sheet.wires() {
            drawn.insert(wire.a);
            drawn.insert(wire.b);
        }
        for label in sheet.labels() {
            drawn.insert(label.at);
        }
        for (_, at, _) in sheet.pin_anchors(j2).expect("anchors") {
            assert!(
                !drawn.contains(&at),
                "J2's pin at {at:?} touches the drawing"
            );
        }

        // A second one is J3, with identities of its own: the session's source never mints one
        // twice.
        let second = insert(&mut session, "A20");
        assert_eq!(second.reference, "J3");
        let sheet =
            SheetFile::parse(&file, session.bytes_of(&file).expect("staged")).expect("reads");
        let uuid = |r: &str| {
            sheet
                .symbols()
                .iter()
                .find(|s| s.reference == r)
                .map(|s| s.uuid.clone())
                .expect("placed")
        };
        assert_ne!(uuid("J2"), uuid("J3"));
        // Each occurrence has a placement key of its own, apart from its symbol, and one bound
        // port per pin: (key, pin) → (root, its symbol, that pin).
        let held = bindings(&session);
        for (r, first_hole) in [("J2", "A10"), ("J3", "A20")] {
            let on: Vec<&Binding> = held
                .iter()
                .filter(|b| b.symbol_uuid.as_deref() == Some(uuid(r).as_str()))
                .collect();
            assert_eq!(
                on.iter().map(|b| b.port.as_str()).collect::<Vec<_>>(),
                ["1", "2", "3"],
                "{r} at {first_hole}"
            );
            for b in &on {
                assert_ne!(b.occurrence, uuid(r), "the key is not the symbol's UUID");
                assert_eq!(b.occurrence, on[0].occurrence, "one occurrence per part");
                assert_eq!(b.sheet_path.as_deref(), Some("/"));
                assert_eq!(b.pin.as_deref(), Some(b.port.as_str()));
            }
        }
        let keys: BTreeSet<&str> = held.iter().map(|b| b.occurrence.as_str()).collect();
        assert_eq!(keys.len(), 3, "head-test, J2's and J3's: {keys:?}");

        // Undo takes the whole insertion back: the symbol and its three leads.
        session.undo().expect("undoes");
        let contacts = contacts_of(&session).expect("reads");
        assert_eq!(contacts.socket_of("J3", "1"), None);
        assert_eq!(contacts.socket_of("J2", "1"), Some("A10"));
    }

    #[test]
    fn an_insertion_is_refused_whole_when_any_part_of_it_cannot_be_written() {
        let session = divider();
        let layout = board_of(&session).expect("reads").expect("a board");
        let contacts = contacts_of(&session).expect("reads");
        let j1 = candidate(&session, "J1_Test");
        let mut identities = Identities::seeded("ailuros-divider");
        let blocked = insertion(
            &session,
            &layout,
            &contacts,
            &j1,
            &pose("A1", 3, false),
            &mut identities,
        )
        .expect_err("A1 is taken");
        assert!(blocked.contains("blocked: J1.1 is there"), "{blocked}");
        // A symbol the project's library does not hold is staged, and the sheet codec refuses it
        // when the edit is previewed, by name: nothing is written.
        let mut absent = j1.clone();
        absent.lib_id = "Ailuros:J9_Test".to_owned();
        let staged = insertion(
            &session,
            &layout,
            &contacts,
            &absent,
            &pose("A10", 3, false),
            &mut identities,
        )
        .expect("the placement is staged");
        let why = session
            .preview(&staged.edit)
            .expect_err("the library has no J9_Test")
            .to_string();
        assert!(
            why.contains("lib_symbols has no definition for \"Ailuros:J9_Test\""),
            "{why}"
        );
    }

    /// The bench derives a rigid seat from the contact rows over the sheet's projection, so an
    /// inserted part must project: its symbol has to carry its footprint.
    #[test]
    fn an_inserted_part_seats_rigidly_on_the_bench() {
        let mut session = divider();
        let j1 = candidate(&session, "J1_Test");
        let layout = board_of(&session).expect("reads").expect("a board");
        let contacts = contacts_of(&session).expect("reads");
        let ins = insertion(
            &session,
            &layout,
            &contacts,
            &j1,
            &pose("A10", 3, false),
            &mut Identities::seeded("ailuros-divider"),
        )
        .expect("J1_Test inserts");
        apply(&mut session, &ins.edit);
        let circuit = crate::driver::ailuros_project::circuit::bind(&session).expect("binds");
        let projected = circuit
            .projection
            .as_ref()
            .expect("the sheet still projects");
        let (_, bent) = circuit
            .prototype
            .expect("a bench and a projection")
            .expect("the prototype derives");
        assert!(!bent.contains(&"J2".to_owned()), "J2 is seated rigidly");
        assert!(
            projected
                .document
                .design()
                .instances
                .values()
                .any(|i| i.label == "J2")
        );
    }

    /// A through-hole part authored in New component: `pins` are (number, y of its pad in mm),
    /// in one column at 2.54 mm, pad 1 square; `outline` is its measured body (width, height,
    /// centre x, centre y).
    pub(crate) fn authored(
        name: &str,
        prefix: &str,
        pins: &[(&str, &str)],
        outline: [&str; 4],
    ) -> lince_ecad::kicad::component::ComponentDraft {
        let mut draft = lince_ecad::kicad::component::ComponentDraft::new(name, prefix)
            .expect("a plain name and prefix");
        draft.draw_body("5.08", "10.16").expect("a body");
        for (number, y) in pins {
            draft.add_pin(number, "", "passive", "left").expect("a pin");
            let shape = if *number == "1" { "rect" } else { "circle" };
            draft
                .add_pad(number, "thru_hole", shape, "0", y, "1.8", "1.8", "1")
                .expect("a pad");
        }
        let [width, height, x, y] = outline;
        draft
            .measure_outline(width, height, x, y)
            .expect("measured");
        assert_eq!(draft.findings(), Vec::<String>::new(), "{name} is whole");
        draft
    }

    /// The behavior model both resistors of [`blank_divider`] link: 1 kΩ.
    pub(crate) const MODEL: &str = "experiments/resistor-1000-ohm.json";

    /// The divider's three nets, by terminal.
    pub(crate) const NETS: [(&str, &[&str]); 3] = [
        ("VIN", &["J1.1", "R1.1"]),
        ("SENSE", &["J1.2", "R1.2", "R2.1"]),
        ("RET", &["J1.3", "R2.2"]),
    ];

    /// Commodity's blank-sheet start, nothing seated yet: a blank project publishes a 1 kΩ
    /// resistor model of the shape New component → Behavior writes; New component authors a
    /// three-lead header and a two-lead resistor linked to that model, every lead 7.62 mm (three
    /// pitches) from the next; Place symbol draws J1, R1 and R2; Label net names the three nets;
    /// and the offered board is laid. The identities it used go on minting.
    pub(crate) fn blank_divider() -> (Session, Identities) {
        divider_with_labels(lince_ecad::kicad::sheet::LabelKind::Global)
    }

    pub(crate) fn divider_with_labels(kind: lince_ecad::kicad::sheet::LabelKind) -> (Session, Identities) {
        use crate::driver::ailuros_project::sheet;
        use lince_ailuros_project::session::Seed;
        use lince_ecad::kicad::component::{LibraryFiles, ModelLink};

        let (mut session, _) = Session::new_project("Seat", Seed::Sheet).expect("a blank sheet");
        session.install_writer(Discipline::Bench, super::super::writer);
        session.install_writer(Discipline::Assembly, bindings::writer);
        let mut ids = Identities::seeded("seat-sheet-part");

        let document = serde_json::json!({
            "schema": lince_mixed_signal::behavior::SCHEMA,
            "id": "resistor-1000-ohm",
            "revision": "1",
            "interface": "resistor/1",
            "evaluator": lince_mixed_signal::behavior::EVALUATORS[0],
            "ports": ["A", "B"],
            "elements": [
                {"id": "body", "kind": "resistor", "pins": ["A", "B"],
                 "ohms": {"value": 1000.0, "unit": "ohm"}}
            ],
            "analyses": ["dc", "transient"],
            "limits": {"value": "1000 ohm", "temperature": "unmodeled"},
            "provenance": {"origin": "authored in New component → Behavior",
                           "validation": "analytic only"},
        });
        let model = serde_json::to_vec_pretty(&document).expect("writes");
        let digest = lince_ailuros_project::session::sha256_hex(&model);
        apply(
            &mut session,
            &Edit::Source {
                path: MODEL.to_owned(),
                bytes: model,
            },
        );

        // New component: the header and the resistor, each accepted as one change set.
        let files = LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .expect("the blank tables");
        let mut resistor = authored(
            "R_TH",
            "R",
            &[("1", "0"), ("2", "7.62")],
            ["2.54", "7.62", "0", "3.81"],
        );
        resistor.link_model(Some(ModelLink {
            file: MODEL.to_owned(),
            revision: "1".to_owned(),
            digest,
            ports: vec![
                ("1".to_owned(), "A".to_owned()),
                ("2".to_owned(), "B".to_owned()),
            ],
        }));
        assert_eq!(resistor.findings(), Vec::<String>::new());
        for draft in [
            authored(
                "Conn_3",
                "J",
                &[("1", "0"), ("2", "7.62"), ("3", "15.24")],
                ["2.54", "15.24", "0", "7.62"],
            ),
            resistor,
        ] {
            let edits = draft.edits(&files, &mut ids).expect("accepted");
            apply(
                &mut session,
                &Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
            );
        }

        // The sheet tools: Place symbol three times, then Label net on every terminal.
        for (lib_id, reference, value, x) in [
            ("Ailuros:Conn_3", "J1", "Conn_3", 25_400_000),
            ("Ailuros:R_TH", "R1", "10k", 50_800_000),
            ("Ailuros:R_TH", "R2", "10k", 76_200_000),
        ] {
            let edit = sheet::place(
                &session,
                lib_id,
                reference,
                value,
                [x, 50_800_000],
                &mut ids,
            )
            .expect("placed");
            apply(&mut session, &Edit::Sheet(edit));
        }
        for (net, terminals) in NETS {
            for terminal in terminals {
                let mut edit = sheet::label(&session, terminal, net, &mut ids).expect("labelled");
                if let lince_ecad::kicad::edit::Change::AddLabel { kind: k, .. } = &mut edit.change {
                    *k = kind;
                }
                apply(&mut session, &Edit::Sheet(edit));
            }
        }

        // Use offered board.
        let (_, bytes) = propose(&session, &Change::Offered).expect("the offered board");
        apply(
            &mut session,
            &Edit::Source {
                path: "bench/layout.json".to_owned(),
                bytes,
            },
        );
        (session, ids)
    }

    /// Seat sheet part: `reference` posed three quarter turns from `first`, so its leads go along
    /// the letters' line, one numbered strip per lead. What it seated, or why nothing was written.
    pub(crate) fn seat_at(
        session: &mut Session,
        ids: &mut Identities,
        reference: &str,
        first: &str,
    ) -> Result<Vec<(String, String)>, String> {
        let layout = board_of(session).expect("reads").expect("a board");
        let contacts = contacts_of(session).expect("reads");
        let seated = seating(
            session,
            &layout,
            &contacts,
            reference,
            &pose(first, 3, false),
            ids,
        )?;
        apply(session, &seated.edit);
        Ok(seated.seated)
    }

    #[test]
    fn seating_uses_named_occurrence_ports_for_the_model() {
        use crate::driver::experiment::view::live;
        let (mut session, mut ids) = blank_divider();
        let sheet = ProjectSheet::read(&kicad_files(&session)).unwrap();
        let terminal = sheet.terminal("R1.2").unwrap();
        let occurrence = "upper-resistor";
        let port = "sense";
        apply(&mut session, &Edit::Batch(vec![
            Edit::Binding(bindings::Change::Define {
                occurrence: occurrence.into(),
                port: port.into(),
            }),
            Edit::Binding(bindings::Change::Bind {
                occurrence: occurrence.into(),
                port: port.into(),
                to: Association::Sheet {
                    sheet_path: terminal.path.clone(),
                    symbol_uuid: terminal.symbol.clone(),
                    pin: terminal.number.clone(),
                },
            }),
        ]));
        seat_at(&mut session, &mut ids, "R1", "B1").unwrap();
        let held = live::bindings_of(&session).unwrap();
        assert_eq!(held.len(), 2);
        assert!(held.get(occurrence, "2").is_none());
        assert_eq!(held.get(occurrence, port).unwrap().sheet_pin().as_ref(), Some(terminal));
        let (_, selected) = live::selections(&session).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].ports["A"], "1");
        assert_eq!(selected[0].ports["B"], port);
    }

    /// Commodity's blank-sheet start ([`blank_divider`]): Seat sheet part seats each drawn part
    /// with no second symbol, and the bench's groups are the sheet's nets, both compared with the
    /// netlist written here by hand. Each resistor gets the model selection insertion writes,
    /// written out here by hand; the header links none and gets none. A blocked lead, a part
    /// already seated and one the sheet does not hold are refused; a part taken off and seated
    /// again keeps its occurrence and its selection.
    #[test]
    fn a_part_drawn_on_the_sheet_is_seated_without_a_second_symbol() {
        use lince_ecad::kicad::sheet::PinId;

        let (mut session, mut ids) = blank_divider();
        let file = format!("electronics/{}", ProjectSheet::read(&kicad_files(&session)).unwrap().root());
        let drawn = session.bytes_of(&file).expect("staged").to_vec();
        let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
            p.iter()
                .map(|(pin, hole)| ((*pin).to_owned(), (*hole).to_owned()))
                .collect()
        };
        assert_eq!(
            seat_at(&mut session, &mut ids, "J1", "A1"),
            Ok(pairs(&[("1", "A1"), ("2", "A4"), ("3", "A7")]))
        );
        assert_eq!(
            seat_at(&mut session, &mut ids, "R1", "B1"),
            Ok(pairs(&[("1", "B1"), ("2", "B4")]))
        );
        // A lead on a taken hole refuses the whole seating, by name.
        let blocked = seat_at(&mut session, &mut ids, "R2", "A4").expect_err("A4 is J1's");
        assert!(
            blocked.contains("R2 was not seated: pin 1 → A4 is blocked: J1.2 is there"),
            "{blocked}"
        );
        assert_eq!(
            seat_at(&mut session, &mut ids, "R2", "C4"),
            Ok(pairs(&[("1", "C4"), ("2", "C7")]))
        );
        assert_eq!(
            session.bytes_of(&file).expect("staged"),
            drawn.as_slice(),
            "seating writes nothing on the sheet"
        );

        // The bench joins exactly the sheet's three nets.
        let mut expected: Vec<BTreeSet<String>> = NETS
            .iter()
            .map(|(_, t)| t.iter().map(|s| (*s).to_owned()).collect())
            .collect();
        expected.sort();
        let read = |session: &Session| {
            let circuit = crate::driver::ailuros_project::circuit::bind(session).expect("binds");
            let named = |groups: &[BTreeSet<PinId>]| -> Vec<BTreeSet<String>> {
                let mut out: Vec<BTreeSet<String>> = groups
                    .iter()
                    .map(|g| circuit.names(g).into_iter().collect())
                    .collect();
                out.sort();
                out
            };
            let sheet = named(&circuit.sheet.intended());
            let bench = named(&circuit.realized.as_ref().expect("a bench").groups);
            let rigid = match &circuit.prototype {
                Some(Ok((_, bent))) => bent.is_empty(),
                _ => false,
            };
            (sheet, bench, rigid, circuit.divergences.len())
        };
        let (on_sheet, on_bench, rigid, differ) = read(&session);
        assert_eq!(on_sheet, expected, "the sheet draws the three nets");
        assert_eq!(on_bench, expected, "the bench joins the same three groups");
        assert!(rigid, "every seated part derives a rigid seat");
        assert_eq!(differ, 0);

        // One occurrence per part, one port per pin, each bound to its own sheet pin.
        let parts = ProjectSheet::read(&kicad_files(&session))
            .expect("reads")
            .parts()
            .expect("parts");
        let held_by = |session: &Session| {
            crate::driver::experiment::view::live::bindings_of(session).expect("reads")
        };
        let occurrence_of = |held: &Bindings, reference: &str| -> BTreeSet<String> {
            let part = parts
                .iter()
                .find(|p| p.reference == reference)
                .expect("drawn");
            let on: Vec<&Binding> = held
                .records()
                .filter(|b| {
                    part.pins
                        .values()
                        .any(|id| b.symbol_uuid.as_deref() == Some(id.symbol.as_str()))
                })
                .collect();
            let ports: Vec<&str> = on.iter().map(|b| b.port.as_str()).collect();
            assert_eq!(ports.len(), part.pins.len(), "{reference}: {ports:?}");
            for b in &on {
                let id = &part.pins[b.port.as_str()];
                assert_eq!(b.pin.as_deref(), Some(id.number.as_str()));
                assert_eq!(b.sheet_path.as_deref(), Some(id.path.as_str()));
            }
            on.iter().map(|b| b.occurrence.clone()).collect()
        };
        let mut keys = BTreeSet::new();
        for reference in ["J1", "R1", "R2"] {
            let one = occurrence_of(&held_by(&session), reference);
            assert_eq!(one.len(), 1, "{reference} is one occurrence");
            keys.extend(one);
        }
        assert_eq!(keys.len(), 3);
        assert_eq!(held_by(&session).len(), 7, "one record per pin");

        // The resistors' selections, as insertion writes them; none for the header.
        let one = |set: BTreeSet<String>| set.into_iter().next().expect("one occurrence");
        let pinned =
            lince_ailuros_project::session::sha256_hex(session.bytes_of(MODEL).expect("the model"));
        let selection = |occurrence: String| ModelSelection {
            occurrence,
            variant: "R_TH".to_owned(),
            interface_revision: "1".to_owned(),
            model: "resistor-1000-ohm".to_owned(),
            model_revision: "1".to_owned(),
            file: MODEL.to_owned(),
            digest: pinned.clone(),
            ports: BTreeMap::from([
                ("A".to_owned(), "1".to_owned()),
                ("B".to_owned(), "2".to_owned()),
            ]),
            overrides: BTreeMap::new(),
        };
        let chosen = |session: &Session| {
            let (_, mut all) =
                crate::driver::experiment::view::live::selections(session).expect("reads");
            all.sort_by(|a, b| a.occurrence.cmp(&b.occurrence));
            all
        };
        let mut expected_selections = vec![
            selection(one(occurrence_of(&held_by(&session), "R1"))),
            selection(one(occurrence_of(&held_by(&session), "R2"))),
        ];
        expected_selections.sort_by(|a, b| a.occurrence.cmp(&b.occurrence));
        assert_eq!(chosen(&session), expected_selections);

        // Refusals write nothing.
        let again = seat_at(&mut session, &mut ids, "J1", "A10").expect_err("seated");
        assert!(
            again.contains("J1 is already seated (pin 1 in A1"),
            "{again}"
        );
        let absent = seat_at(&mut session, &mut ids, "R9", "A10").expect_err("not drawn");
        assert!(absent.contains("the sheet holds no R9"), "{absent}");

        // R1 taken off and seated elsewhere keeps its occurrence and adds no record.
        let before = occurrence_of(&held_by(&session), "R1");
        apply(
            &mut session,
            &Edit::Batch(
                ["1", "2"]
                    .into_iter()
                    .map(|pin| {
                        Edit::Bench(Command::Vacate {
                            part: "R1".to_owned(),
                            pin: pin.to_owned(),
                        })
                    })
                    .collect(),
            ),
        );
        assert_eq!(
            seat_at(&mut session, &mut ids, "R1", "D1"),
            Ok(pairs(&[("1", "D1"), ("2", "D4")]))
        );
        assert_eq!(held_by(&session).len(), 7, "no record is added");
        assert_eq!(occurrence_of(&held_by(&session), "R1"), before);
        assert_eq!(
            chosen(&session),
            expected_selections,
            "the selection is kept, not written again"
        );
        assert_eq!(
            read(&session).1,
            expected,
            "D1 and D4 are on the same strips"
        );

        // Undo takes the seating back whole.
        session.undo().expect("undoes");
        let contacts = contacts_of(&session).expect("reads");
        assert_eq!(contacts.socket_of("R1", "1"), None);
        assert_eq!(contacts.socket_of("J1", "1"), Some("A1"));
    }

    #[test]
    fn a_selected_sheet_pin_names_the_holes_of_its_lead() {
        let session = divider();
        let files = kicad_files(&session);
        let part = ProjectSheet::read(&files)
            .expect("reads")
            .parts()
            .expect("parts")
            .into_iter()
            .find(|p| p.reference == "J1")
            .expect("J1");
        let id = &part.pins["2"];
        let (holes, line) = terminal_holes(
            &session,
            &ObjectKey::SheetPin {
                sheet_path: id.path.clone(),
                symbol: id.symbol.clone(),
                pin: "2".to_owned(),
            },
        )
        .expect("resolves")
        .expect("a terminal");
        assert_eq!(holes, ["A2"]);
        assert!(
            line.starts_with("J1 ") && line.ends_with("lead in A2"),
            "{line}"
        );
        assert_eq!(
            terminal_holes(
                &session,
                &ObjectKey::Contact {
                    hole: "A2".to_owned()
                }
            ),
            Ok(None)
        );
    }

    /// Behavior: "No footprint is required to test a leaded part on a breadboard." A resistor
    /// drawn in New component with two leads measured 10.16 mm apart and no pads is accepted with
    /// no footprint file, drawn on the sheet as R3 beside R2, and seated by Seat sheet part: its
    /// leads land four holes apart, as measured, and the bench's prototype derives with it.
    #[test]
    fn a_leaded_part_with_no_footprint_is_seated_on_the_breadboard() {
        use crate::driver::ailuros_project::sheet;
        use lince_ecad::kicad::component::{ComponentDraft, LibraryFiles};

        let (mut session, mut ids) = blank_divider();
        let files = LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .expect("the blank tables");
        let mut leaded = ComponentDraft::new("R_Leaded", "R").expect("a draft");
        leaded.draw_body("5.08", "7.62").expect("a body");
        leaded.add_pin("1", "A", "passive", "left").expect("pin 1");
        leaded.add_pin("2", "B", "passive", "left").expect("pin 2");
        leaded.add_lead("1", "0", "0", "0.6").expect("lead 1");
        leaded.add_lead("2", "0", "10.16", "0.6").expect("lead 2");
        assert_eq!(
            leaded.findings(),
            Vec::<String>::new(),
            "no footprint is asked for"
        );
        let edits = leaded.edits(&files, &mut ids).expect("accepted");
        apply(
            &mut session,
            &Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
        );
        let footprint = format!("electronics/{}", files.footprint_file("R_Leaded"));
        assert!(
            session.bytes_of(&footprint).is_none(),
            "no footprint file is written"
        );

        let edit = sheet::place(
            &session,
            "Ailuros:R_Leaded",
            "R3",
            "1k",
            [101_600_000, 50_800_000],
            &mut ids,
        )
        .expect("placed");
        apply(&mut session, &Edit::Sheet(edit));
        for (terminal, net) in [("R3.1", "SENSE"), ("R3.2", "RET")] {
            let edit = sheet::label(&session, terminal, net, &mut ids).expect("labelled");
            apply(&mut session, &Edit::Sheet(edit));
        }
        assert_eq!(
            seat_at(&mut session, &mut ids, "R3", "A20"),
            Ok(vec![
                ("1".to_owned(), "A20".to_owned()),
                ("2".to_owned(), "A24".to_owned())
            ])
        );
        let circuit = crate::driver::ailuros_project::circuit::bind(&session).expect("binds");
        circuit
            .prototype
            .expect("a bench and a projection")
            .expect("the prototype derives with the leaded part");
    }
}
