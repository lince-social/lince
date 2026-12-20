//! **Update the board from the sheet** (11, "Preview additions, removals and changed nets when the
//! schematic changes. Match by identity across renames. Keep unrelated tracks and placement locks.
//! Offer deliberate back-annotation for edits such as swapping equivalent pins. Reject an outdated
//! proposal with its conflicting edits visible").
//!
//! [`wanted`] reads what the sheet asks of the board: every part of the whole hierarchy with its
//! instance path, reference, value, footprint and the net of each pad, the same reading the
//! board writer places a new board from. [`propose`] compares it with a board and proposes the
//! edits that bring the board to it, every one named in [`Proposal::items`]:
//!
//! - A placement is matched to its symbol by identity alone: the instance path it carries as
//!   `(path ...)`. A renamed reference is a rename of the same placement, never a removal and an
//!   addition, so its pose, its tracks and its bindings stay.
//! - A symbol no placement answers to is an addition, placed on the front in the first free room
//!   inside the outline, clear of every pad, track and via (`find_room`).
//! - A placement whose symbol is gone is a removal; a changed footprint is a replacement at the
//!   same pose. A locked placement is neither removed nor replaced: it is kept and named.
//! - A pad whose net differs is a changed net. A net whose pads all carry a new name, and only
//!   they, is a renamed net, and its tracks and vias are renamed with it. Every other track and
//!   via is kept exactly as it is.
//! - Two pads of one part whose nets are exactly exchanged are a [`Swap`] the board made. The
//!   proposal still sets them back to the sheet, and [`back_annotate`] offers the deliberate
//!   alternative: change the sheet to agree with the board, for a part whose two pins are
//!   equivalent.
//!
//! A proposal remembers the board it was read from. [`Proposal::conflicts`] names every object it
//! edits that has changed since, so an outdated proposal is refused with its conflicting edits in
//! view rather than applied over them.

use std::collections::{BTreeMap, BTreeSet};

use crate::kicad::board::{BoardFile, Placement};
use crate::kicad::circuit::ProjectSheet;
use crate::kicad::component::{local_footprint, local_part};
use crate::kicad::edit::{Change, Edit, Target};
use crate::kicad::footprint::Pad;
use crate::kicad::frame;
use crate::kicad::sheet::PinId;
use crate::kicad::symbol::ElectricalType;
use crate::kicad::{Identities, Side, nm_to_mm};
use crate::{Point, Result};

/// The most parts one update reads from the sheet.
pub const MAX_PARTS: usize = 512;
/// The least copper-to-copper gap an added part keeps from what is already on the board, nm.
pub const ROOM_GAP: i64 = 500_000;
/// The pitch the free room for an added part is searched on, nm.
pub const ROOM_STEP: i64 = 1_270_000;
/// The most positions the search for free room tries before it gives up by name.
pub const MAX_ROOM_TRIES: usize = 40_000;

/// One part as the sheet asks the board to carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// Its reference designator.
    pub reference: String,
    /// The KiCad instance path a board placement carries as `(path ...)`.
    pub path: String,
    /// Equivalent instance paths for this particular component.
    pub footprint_paths: BTreeSet<String>,
    /// Its `Value`.
    pub value: String,
    /// Its footprint, `Nickname:Name`.
    pub lib_id: String,
    /// The footprint file's text, as [`Change::PlaceLibraryFootprint`] copies it.
    pub text: String,
    /// The footprint's pads, in its own frame.
    pub pads: Vec<Pad>,
    /// The net of each pad by number: the projection's net of the pin of that number.
    pub nets: BTreeMap<String, String>,
}

/// What the sheet asks of the board, from the project's KiCad files by their name inside the
/// KiCad project (`divider.kicad_sch`, `fp-lib-table`, `Ailuros.pretty/R_Test.kicad_mod`). Every
/// part of the hierarchy, each with the footprint its symbol names, read from the project's own
/// library and checked pin for pad. Refused by name when a reference names two parts, a footprint
/// is missing or a pin and a pad do not meet.
pub fn wanted(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<Wanted>> {
    let sheet = ProjectSheet::read(files)?;
    let parts = sheet.parts()?;
    if parts.len() > MAX_PARTS {
        return Err(format!("the sheet holds more than {MAX_PARTS} parts"));
    }
    // Each sheet terminal's net, named as the board writer names it.
    let mut net_of: BTreeMap<PinId, String> = BTreeMap::new();
    if !parts.is_empty() {
        let projection = sheet.project(files, 1)?;
        let mut named = BTreeMap::new();
        for net in projection.document.design().nets.values() {
            for pin in &net.pins {
                named.insert(*pin, net.name.clone());
            }
        }
        for (sheet_pin, pin) in &projection.pins {
            if let Some(name) = named.get(pin) {
                net_of.insert(sheet_pin.clone(), name.clone());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for part in parts {
        let reference = part.reference.clone();
        if !seen.insert(reference.clone()) {
            return Err(format!(
                "{reference} names two parts of the sheet; annotate it before updating the board"
            ));
        }
        if part.footprint.trim().is_empty() {
            return Err(format!(
                "{reference} is a leaded part with no footprint: a breadboard takes its leads, and \
                 a board needs its land pattern drawn in New component first"
            ));
        }
        local_part(files, &part.symbol, &part.footprint)
            .map_err(|why| format!("{reference} cannot take {}: {why}", part.footprint))?;
        let (file, footprint) = local_footprint(files, &part.footprint)
            .map_err(|why| format!("{reference}: {why}"))?;
        let text = files
            .get(&file)
            .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
            .ok_or_else(|| format!("{reference}: {file} is not UTF-8 text"))?;
        let pads = footprint.footprint().pads.clone();
        let nets = pads
            .iter()
            .filter_map(|pad| {
                let net = net_of.get(part.pins.get(&pad.number)?)?;
                Some((pad.number.clone(), net.clone()))
            })
            .collect();
        let value = part
            .pins
            .values()
            .next()
            .and_then(|pin| sheet.at(&pin.path)?.symbol_by_uuid(&pin.symbol))
            .map(|s| s.value.clone())
            .unwrap_or_default();
        out.push(Wanted {
            reference,
            footprint_paths: sheet.footprint_paths(&part),
            path: part.path,
            value,
            lib_id: part.footprint,
            text,
            pads,
            nets,
        });
    }
    Ok(out)
}

/// One change a proposal makes, as a builder reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A part the sheet has and the board does not: placed at `at` on the front.
    Add {
        /// Its reference.
        reference: String,
        /// Its footprint.
        lib_id: String,
        /// Where it is placed, nm.
        at: Point,
    },
    /// A placement whose symbol is gone from the sheet.
    Remove {
        /// Its reference.
        reference: String,
    },
    /// The same placement under the reference its symbol now has.
    Rename {
        /// The board's reference.
        from: String,
        /// The sheet's.
        to: String,
    },
    /// A changed `Value`.
    Value {
        /// The part.
        reference: String,
        /// The board's value.
        from: String,
        /// The sheet's.
        to: String,
    },
    /// A changed footprint: the placement replaced at the same pose.
    Footprint {
        /// The part.
        reference: String,
        /// The board's footprint.
        from: String,
        /// The sheet's.
        to: String,
    },
    /// One pad's changed net.
    Net {
        /// The part.
        reference: String,
        /// The pad number.
        pad: String,
        /// The board's net, empty for none.
        from: String,
        /// The sheet's, empty for none.
        to: String,
    },
    /// A net renamed with its copper: every pad on `from`, and only they, now on `to`.
    RenameNet {
        /// The board's name.
        from: String,
        /// The sheet's.
        to: String,
        /// How many pads carry it.
        pads: usize,
        /// How many tracks and vias are renamed with it.
        copper: usize,
    },
    /// A locked placement the update would move, replace or remove, kept as it is.
    Locked {
        /// The part.
        reference: String,
        /// What the update would have done.
        why: String,
    },
}

impl std::fmt::Display for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Add {
                reference,
                lib_id,
                at,
            } => write!(
                f,
                "add {reference} ({lib_id}) at ({}, {}) mm on the front",
                nm_to_mm(at[0]),
                nm_to_mm(at[1])
            ),
            Self::Remove { reference } => write!(f, "remove {reference}"),
            Self::Rename { from, to } => write!(f, "rename {from} to {to}"),
            Self::Value {
                reference,
                from,
                to,
            } => write!(f, "{reference} value {from} → {to}"),
            Self::Footprint {
                reference,
                from,
                to,
            } => write!(f, "{reference} footprint {from} → {to}, at the same pose"),
            Self::Net {
                reference,
                pad,
                from,
                to,
            } => write!(
                f,
                "{reference}.{pad} net {} → {}",
                if from.is_empty() { "none" } else { from.as_str() },
                if to.is_empty() { "none" } else { to.as_str() }
            ),
            Self::RenameNet {
                from,
                to,
                pads,
                copper,
            } => write!(
                f,
                "rename net {from} to {to} ({pads} pad(s), {copper} track(s) and via(s))"
            ),
            Self::Locked { reference, why } => write!(f, "keep locked {reference}: {why}"),
        }
    }
}

/// Two pads of one part whose nets the board exchanged against the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swap {
    /// The part's reference on the sheet.
    pub reference: String,
    /// The KiCad instance path of its symbol.
    pub path: String,
    /// The two pad numbers.
    pub pads: [String; 2],
    /// The board's net on each of them.
    pub nets: [String; 2],
}

/// What a proposal leaves exactly as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// Placements no edit touches.
    pub placements: usize,
    /// Tracks no edit touches.
    pub tracks: usize,
    /// Vias no edit touches.
    pub vias: usize,
}

/// A placement as the proposal read it, to tell later whether it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    reference: String,
    lib_id: String,
    at: Point,
    rotation_mdeg: i32,
    side: Side,
    nets: BTreeMap<String, String>,
    locked: bool,
}

impl Seen {
    fn of(p: &Placement) -> Self {
        Seen {
            reference: p.reference().unwrap_or("?").to_owned(),
            lib_id: p.lib_id.clone(),
            at: p.at,
            rotation_mdeg: p.rotation_mdeg,
            side: p.side,
            nets: p.nets.clone(),
            locked: p.locked,
        }
    }
}

/// The edits that bring one board to the sheet, each named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// The KiCad board file's name inside its project.
    pub board: String,
    /// Every change, in the order the edits make them.
    pub items: Vec<Item>,
    /// Exchanged pad nets [`back_annotate`] can carry to the sheet instead.
    pub swaps: Vec<Swap>,
    /// The edits, one guarded change set.
    pub edits: Vec<Edit>,
    /// What stays exactly as it is.
    pub kept: Kept,
    /// Every placement an edit addresses, as it was read, by UUID.
    edited: BTreeMap<String, Seen>,
    /// The instance path of every part this proposal adds.
    added: Vec<(String, String)>,
    /// The names of the nets this proposal renames on tracks and vias, with how many carry each.
    renamed: BTreeMap<String, usize>,
}

impl Proposal {
    /// Whether the board already agrees with the sheet.
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.items.is_empty()
    }

    /// Every object this proposal edits that `now` shows changed since it was read, named with
    /// what changed: a placement moved, turned, flipped, renamed, relocked, refitted, re-netted
    /// or removed, a part it adds placed already, or a renamed net whose copper changed. Empty
    /// when nothing it relies on changed.
    pub fn conflicts(&self, now: &BoardFile) -> Vec<String> {
        let mut out = Vec::new();
        for (uuid, then) in &self.edited {
            let name = &then.reference;
            let Some(p) = now.placement(uuid) else {
                out.push(format!("{name} was removed from the board since the proposal"));
                continue;
            };
            let seen = Seen::of(p);
            if seen.at != then.at || seen.rotation_mdeg != then.rotation_mdeg {
                out.push(format!(
                    "{name} was moved since the proposal, from ({}, {}) mm at {}° to ({}, {}) mm \
                     at {}°",
                    nm_to_mm(then.at[0]),
                    nm_to_mm(then.at[1]),
                    crate::kicad::mdeg_to_deg(then.rotation_mdeg),
                    nm_to_mm(seen.at[0]),
                    nm_to_mm(seen.at[1]),
                    crate::kicad::mdeg_to_deg(seen.rotation_mdeg)
                ));
            }
            if seen.side != then.side {
                out.push(format!("{name} was flipped since the proposal"));
            }
            if seen.reference != then.reference {
                out.push(format!(
                    "{name} was renamed {} since the proposal",
                    seen.reference
                ));
            }
            if seen.lib_id != then.lib_id {
                out.push(format!(
                    "{name} was refitted with {} since the proposal",
                    seen.lib_id
                ));
            }
            if seen.locked != then.locked {
                out.push(format!("{name} was locked or unlocked since the proposal"));
            }
            for (pad, net) in &seen.nets {
                if then.nets.get(pad) != Some(net) {
                    out.push(format!(
                        "{name}.{pad} was put on {net} since the proposal"
                    ));
                }
            }
        }
        for (reference, path) in &self.added {
            if let Some(p) = now
                .placements()
                .iter()
                .find(|p| p.path.as_deref() == Some(path.as_str()))
            {
                out.push(format!(
                    "{reference} was placed since the proposal, as {}",
                    p.reference().unwrap_or("?")
                ));
            }
        }
        for (net, count) in &self.renamed {
            let carried = now
                .segments()
                .iter()
                .filter(|s| s.net.as_deref() == Some(net.as_str()))
                .count()
                + now
                    .vias()
                    .iter()
                    .filter(|v| v.net.as_deref() == Some(net.as_str()))
                    .count();
            if carried != *count {
                out.push(format!(
                    "the copper named {net} changed since the proposal: {count} track(s) and \
                     via(s) then, {carried} now"
                ));
            }
        }
        out
    }
}

/// The proposal that brings `board` (the KiCad file `name`) to `wanted`. See the module text for
/// every rule. Refused by name when two placements claim one symbol, an added part's reference is
/// already carried by a placement that stays, or an added part finds no free room.
pub fn propose(
    board: &BoardFile,
    name: &str,
    wanted: &[Wanted],
    ids: &mut Identities,
) -> Result<Proposal> {
    let mut aliases = BTreeMap::new();
    for w in wanted {
        for path in &w.footprint_paths {
            if aliases.insert(path.as_str(), w.path.as_str()).is_some() {
                return Err(format!("More than one part has footprint path {path}"));
            }
        }
    }
    let mut by_path: BTreeMap<&str, &Placement> = BTreeMap::new();
    for p in board.placements() {
        if let Some(path) = p.path.as_deref()
            && let Some(other) = by_path.insert(aliases.get(path).copied().unwrap_or(path), p)
        {
            return Err(format!(
                "{} and {} both answer to the symbol at {path}; remove one before updating",
                other.reference().unwrap_or("?"),
                p.reference().unwrap_or("?")
            ));
        }
    }
    let mut items = Vec::new();
    let mut edits = Vec::new();
    let mut edited: BTreeMap<String, Seen> = BTreeMap::new();
    let mut swaps = Vec::new();
    // Every pad-net difference of a matched placement: (placement uuid, reference, pad, from, to).
    let mut differences: Vec<(String, String, String, String, String)> = Vec::new();
    let mut removed: BTreeSet<String> = BTreeSet::new();
    // The reference each placement that stays will carry.
    let mut staying: BTreeMap<String, String> = BTreeMap::new();
    let edit = |target: Target, change: Change| Edit {
        file: name.to_owned(),
        target,
        change,
    };

    for w in wanted {
        let Some(p) = by_path.get(w.path.as_str()).copied() else {
            continue;
        };
        let reference = p.reference().unwrap_or("?").to_owned();
        if p.lib_id != w.lib_id {
            if p.locked {
                items.push(Item::Locked {
                    reference: reference.clone(),
                    why: format!("its footprint {} is not replaced by {}", p.lib_id, w.lib_id),
                });
                staying.insert(p.uuid.clone(), reference);
                continue;
            }
            if reference != w.reference {
                items.push(Item::Rename {
                    from: reference.clone(),
                    to: w.reference.clone(),
                });
            }
            items.push(Item::Footprint {
                reference: w.reference.clone(),
                from: p.lib_id.clone(),
                to: w.lib_id.clone(),
            });
            edited.insert(p.uuid.clone(), Seen::of(p));
            removed.insert(p.uuid.clone());
            edits.push(edit(
                Target::Placement {
                    uuid: p.uuid.clone(),
                },
                Change::RemoveFootprint,
            ));
            edits.push(edit(
                Target::Root,
                Change::PlaceLibraryFootprint {
                    text: w.text.clone(),
                    lib_id: w.lib_id.clone(),
                    uuid: ids.next(),
                    at: p.at,
                    rotation_mdeg: p.rotation_mdeg,
                    side: p.side,
                    path: Some(w.path.clone()),
                    reference: w.reference.clone(),
                    value: w.value.clone(),
                    nets: w.nets.clone(),
                },
            ));
            continue;
        }
        staying.insert(p.uuid.clone(), w.reference.clone());
        let property = |key: &str, value: &str| {
            edit(
                Target::SymbolProperty {
                    uuid: p.uuid.clone(),
                    key: key.to_owned(),
                },
                Change::SetProperty {
                    value: value.to_owned(),
                },
            )
        };
        if reference != w.reference {
            items.push(Item::Rename {
                from: reference.clone(),
                to: w.reference.clone(),
            });
            edits.push(property("Reference", &w.reference));
            edited.insert(p.uuid.clone(), Seen::of(p));
        }
        let value = p.footprint.property("Value").unwrap_or_default();
        if value != w.value {
            items.push(Item::Value {
                reference: w.reference.clone(),
                from: value.to_owned(),
                to: w.value.clone(),
            });
            edits.push(property("Value", &w.value));
            edited.insert(p.uuid.clone(), Seen::of(p));
        }
        let numbers: BTreeSet<&String> = p.footprint.pads.iter().map(|pad| &pad.number).collect();
        let mut here = Vec::new();
        for number in numbers {
            if number.is_empty() {
                continue;
            }
            let from = p.nets.get(number).cloned().unwrap_or_default();
            let to = w.nets.get(number).cloned().unwrap_or_default();
            if from != to {
                here.push((number.clone(), from, to));
            }
        }
        if let [(a, a_from, a_to), (b, b_from, b_to)] = here.as_slice()
            && a_from == b_to
            && b_from == a_to
            && !a_from.is_empty()
            && !b_from.is_empty()
        {
            swaps.push(Swap {
                reference: w.reference.clone(),
                path: w.path.clone(),
                pads: [a.clone(), b.clone()],
                nets: [a_from.clone(), b_from.clone()],
            });
        }
        for (pad, from, to) in here {
            differences.push((p.uuid.clone(), w.reference.clone(), pad, from, to));
        }
    }

    // A net renamed with its copper: every board pad on `from` moves to `to`, and no board pad
    // was on `to` before.
    let mut board_pads: BTreeMap<&str, usize> = BTreeMap::new();
    for p in board.placements() {
        for net in p.nets.values().filter(|n| !n.is_empty()) {
            *board_pads.entry(net.as_str()).or_default() += 1;
        }
    }
    let mut moves: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (_, _, _, from, to) in &differences {
        if !from.is_empty() && !to.is_empty() {
            *moves.entry((from.as_str(), to.as_str())).or_default() += 1;
        }
    }
    let mut renames: BTreeMap<String, String> = BTreeMap::new();
    for ((from, to), count) in &moves {
        let all_moved = board_pads.get(from) == Some(count);
        let target_free = !board_pads.contains_key(to);
        let one_target = moves.keys().filter(|(f, _)| f == from).count() == 1;
        if all_moved && target_free && one_target {
            renames.insert((*from).to_owned(), (*to).to_owned());
        }
    }
    let mut renamed: BTreeMap<String, usize> = BTreeMap::new();
    for (from, to) in &renames {
        let mut copper = 0;
        for s in board.segments().iter().filter(|s| s.net.as_deref() == Some(from.as_str())) {
            edits.push(edit(
                Target::Segment {
                    uuid: s.uuid.clone(),
                },
                Change::SetPadNet { net: to.clone() },
            ));
            copper += 1;
        }
        for v in board.vias().iter().filter(|v| v.net.as_deref() == Some(from.as_str())) {
            edits.push(edit(
                Target::Via {
                    uuid: v.uuid.clone(),
                },
                Change::SetPadNet { net: to.clone() },
            ));
            copper += 1;
        }
        items.push(Item::RenameNet {
            from: from.clone(),
            to: to.clone(),
            pads: board_pads.get(from.as_str()).copied().unwrap_or(0),
            copper,
        });
        renamed.insert(from.clone(), copper);
    }
    for (uuid, reference, pad, from, to) in differences {
        if renames.get(&from) != Some(&to) {
            items.push(Item::Net {
                reference: reference.clone(),
                pad: pad.clone(),
                from: from.clone(),
                to: to.clone(),
            });
        }
        if let Some(p) = board.placement(&uuid) {
            edited.insert(uuid.clone(), Seen::of(p));
        }
        edits.push(edit(
            Target::Pad {
                footprint: uuid,
                pad,
            },
            Change::SetPadNet { net: to },
        ));
    }

    // Placements whose symbol is gone. A board-only placement (no path) is the builder's own.
    for p in board.placements() {
        let Some(path) = p.path.as_deref() else {
            staying.insert(p.uuid.clone(), p.reference().unwrap_or("?").to_owned());
            continue;
        };
        if aliases.contains_key(path) {
            continue;
        }
        let reference = p.reference().unwrap_or("?").to_owned();
        if p.locked {
            items.push(Item::Locked {
                reference: reference.clone(),
                why: "its symbol is gone from the sheet; remove it deliberately".to_owned(),
            });
            staying.insert(p.uuid.clone(), reference);
            continue;
        }
        items.push(Item::Remove {
            reference: reference.clone(),
        });
        edited.insert(p.uuid.clone(), Seen::of(p));
        removed.insert(p.uuid.clone());
        edits.push(edit(
            Target::Placement {
                uuid: p.uuid.clone(),
            },
            Change::RemoveFootprint,
        ));
    }

    // Parts the board does not carry yet.
    let mut occupied = obstacles(board, &removed);
    let mut added = Vec::new();
    for w in wanted.iter().filter(|w| !by_path.contains_key(w.path.as_str())) {
        if let Some(uuid) = staying
            .iter()
            .find(|(_, r)| **r == w.reference)
            .map(|(u, _)| u)
        {
            let holder = board
                .placement(uuid)
                .and_then(Placement::reference)
                .unwrap_or("?");
            return Err(format!(
                "the sheet adds {}, but the board keeps {holder} under that name for another \
                 symbol; rename or remove it first",
                w.reference
            ));
        }
        let at = find_room(board, &w.pads, &occupied).ok_or_else(|| {
            format!(
                "no free room on the board for {} ({}); enlarge the outline or make room",
                w.reference, w.lib_id
            )
        })?;
        for pad in &w.pads {
            occupied.push(Obstacle::Pad {
                at: [at[0] + pad.at[0], at[1] + pad.at[1]],
                radius: pad.size[0].max(pad.size[1]) / 2,
            });
        }
        items.push(Item::Add {
            reference: w.reference.clone(),
            lib_id: w.lib_id.clone(),
            at,
        });
        added.extend(w.footprint_paths.iter().map(|path| (w.reference.clone(), path.clone())));
        edits.push(edit(
            Target::Root,
            Change::PlaceLibraryFootprint {
                text: w.text.clone(),
                lib_id: w.lib_id.clone(),
                uuid: ids.next(),
                at,
                rotation_mdeg: 0,
                side: Side::Front,
                path: Some(w.path.clone()),
                reference: w.reference.clone(),
                value: w.value.clone(),
                nets: w.nets.clone(),
            },
        ));
    }

    let renaming = |net: &Option<String>| net.as_deref().is_some_and(|n| renamed.contains_key(n));
    let kept = Kept {
        placements: board
            .placements()
            .iter()
            .filter(|p| !edited.contains_key(&p.uuid))
            .count(),
        tracks: board.segments().iter().filter(|s| !renaming(&s.net)).count(),
        vias: board.vias().iter().filter(|v| !renaming(&v.net)).count(),
    };
    Ok(Proposal {
        board: name.to_owned(),
        items,
        swaps,
        edits,
        kept,
        edited,
        added,
        renamed,
    })
}

/// Copper an added part keeps clear of.
#[derive(Clone, Copy, Debug)]
enum Obstacle {
    /// A pad or a via land, as a disc.
    Pad { at: Point, radius: i64 },
    /// A track.
    Track { start: Point, end: Point, width: i64 },
}

/// Every pad, track and via of `board`, leaving out the placements in `removed`.
fn obstacles(board: &BoardFile, removed: &BTreeSet<String>) -> Vec<Obstacle> {
    let mut out = Vec::new();
    for p in board.placements().iter().filter(|p| !removed.contains(&p.uuid)) {
        for pad in &p.footprint.pads {
            out.push(Obstacle::Pad {
                at: p.pad_at(pad),
                radius: pad.size[0].max(pad.size[1]) / 2,
            });
        }
    }
    for s in board.segments() {
        out.push(Obstacle::Track {
            start: s.start,
            end: s.end,
            width: s.width,
        });
    }
    for v in board.vias() {
        out.push(Obstacle::Pad {
            at: v.at,
            radius: v.size / 2,
        });
    }
    out
}

/// The distance from `p` to the segment `a`–`b`, nm.
fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (px, py) = (p[0] as f64, p[1] as f64);
    let (ax, ay) = (a[0] as f64, a[1] as f64);
    let (dx, dy) = (b[0] as f64 - ax, b[1] as f64 - ay);
    let length = dx * dx + dy * dy;
    let t = if length <= 0.0 {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / length).clamp(0.0, 1.0)
    };
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// The first anchor, on a [`ROOM_STEP`] grid inside the outline, scanned row by row from the
/// top left, where every pad of a front-side, unturned footprint with `pads` lies wholly on the
/// board, out of every cutout and at least [`ROOM_GAP`] from every `occupied` copper. `None`
/// when there is no such place, or the board has no outline.
fn find_room(
    board: &BoardFile,
    pads: &[Pad],
    occupied: &[Obstacle],
) -> Option<Point> {
    let (outline, cutouts) = frame::outline(board).ok()?;
    let [low, high] = outline.extent();
    let on_board = |p: Point| outline.contains(p) && !cutouts.iter().any(|c| c.contains(p));
    let mut tries = 0;
    let mut y = low[1] + ROOM_STEP;
    while y < high[1] {
        let mut x = low[0] + ROOM_STEP;
        while x < high[0] {
            tries += 1;
            if tries > MAX_ROOM_TRIES {
                return None;
            }
            let fits = pads.iter().all(|pad| {
                let at = [x + pad.at[0], y + pad.at[1]];
                let r = pad.size[0].max(pad.size[1]) / 2;
                let edge = [
                    [at[0] - r, at[1]],
                    [at[0] + r, at[1]],
                    [at[0], at[1] - r],
                    [at[0], at[1] + r],
                ];
                on_board(at)
                    && edge.iter().all(|e| on_board(*e))
                    && occupied.iter().all(|o| match *o {
                        Obstacle::Pad { at: other, radius } => {
                            let gap = (r + radius + ROOM_GAP) as f64;
                            to_segment(at, other, other) >= gap
                        }
                        Obstacle::Track { start, end, width } => {
                            to_segment(at, start, end) >= (r + width / 2 + ROOM_GAP) as f64
                        }
                    })
            });
            if fits {
                return Some([x, y]);
            }
            x += ROOM_STEP;
        }
        y += ROOM_STEP;
    }
    None
}

/// The sheet edit that carries `swap` back to the sheet instead of undoing it on the board: the
/// symbol turned half a turn where it stands, which exchanges what its two pins touch. Offered
/// only where that is exactly the swap: a symbol with two pins, both passive (equivalent), whose
/// anchors lie on opposite sides of the symbol's own anchor, in a sheet placed once. Anything
/// else is refused by name, so a swap of pins that are not equivalent is never written back.
/// `files` are the project's KiCad files by their name inside the project.
pub fn back_annotate(files: &BTreeMap<String, Vec<u8>>, swap: &Swap) -> Result<Edit> {
    let uuid = swap
        .path
        .rsplit('/')
        .next()
        .filter(|u| !u.is_empty())
        .ok_or_else(|| {
            format!(
                "{}: its instance path {:?} names no symbol",
                swap.reference, swap.path
            )
        })?;
    let project = ProjectSheet::read(files)?;
    let (path, _) = swap.path.rsplit_once('/').ok_or("Missing placement path")?;
    let sheet = project.at(project.instance_path(path)).ok_or_else(|| {
        format!("{}: its sheet path {path} is missing", swap.reference)
    })?;
    let name = sheet.source().file();
    let symbol = sheet.symbol_by_uuid(uuid).ok_or_else(|| {
        format!("{}: no symbol {uuid} on {name}", swap.reference)
    })?;
    let count = project.placements_of(name, uuid);
    let refuse =
        |why: String| Err(format!("{} cannot carry the swap back: {why}", swap.reference));
    if count > 1 {
        return refuse(format!(
            "{name} is placed {} times, and turning the symbol would swap every placement",
            count
        ));
    }
    let anchors = sheet.pin_anchors(symbol)?;
    let numbers: BTreeSet<&str> = anchors.iter().map(|(n, _, _)| n.as_str()).collect();
    let swapped: BTreeSet<&str> = swap.pads.iter().map(String::as_str).collect();
    if anchors.len() != 2 || numbers != swapped {
        return refuse(format!(
            "its symbol {} has the pins {}, not exactly the two pins {} and {}",
            symbol.lib_id,
            numbers.into_iter().collect::<Vec<_>>().join(", "),
            swap.pads[0],
            swap.pads[1]
        ));
    }
    if let Some((number, _, role)) = anchors
        .iter()
        .find(|(_, _, role)| *role != ElectricalType::Passive)
    {
        return refuse(format!(
            "pin {number} is {role:?}, and only two passive pins are equivalent"
        ));
    }
    let (a, b) = (anchors[0].1, anchors[1].1);
    if a[0] + b[0] != 2 * symbol.at[0] || a[1] + b[1] != 2 * symbol.at[1] {
        return refuse(
            "its two pins do not lie opposite each other about its anchor, so half a turn \
             would move its wires"
                .to_owned(),
        );
    }
    Ok(Edit {
        file: name.to_owned(),
        target: Target::Symbol {
            uuid: uuid.to_owned(),
        },
        change: Change::MovePlacement {
            to: symbol.at,
            rotation_mdeg: (symbol.rotation_mdeg + 180_000).rem_euclid(360_000),
        },
    })
}
