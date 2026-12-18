//! **Add board from sheet** (Ailuros 11), the board editor's own pieces: the typed plan
//! ([`BoardPlan::parse`]: the copper stack, the outline and any footprint other than the one a
//! symbol names), the stack's cross-section, and the routes laid on the board after it exists. The
//! board itself is written by the project's writer (`Session::add_board_from_sheet_with` in
//! `lince-ailuros-project`), which places each library footprint whole through
//! [`Change::PlaceLibraryFootprint`] in a row [`ROW_GAP`] apart, at most [`MAX_OUTLINE`] a side.
//!
//! [`Stack::section`] is the cross-section the board view shows: each copper layer and the
//! dielectric between, from the front face down, as a standard 1.6 mm build.
//!
//! **A route keeps its net.** [`route_net`] lays one net from a pad to a pad as KiCad edits: a
//! track on the first pad's layer, a through via where the route changes layer, and a track on
//! the second pad's layer. Both pads must already carry the net, and each track must lie on a
//! copper layer its pad reaches, so a surface pad on the back of a flipped part takes a track on
//! the back alone.

use std::collections::BTreeMap;

use crate::kicad::board::{BoardFile, Placement};
use crate::kicad::edit::{Change, Edit, Target};
use crate::kicad::footprint::Pad;
use crate::kicad::frame;
use crate::kicad::{Identities, mm_to_nm, nm_to_mm};
use crate::{Point, Result};

/// The gap between two parts of the first row, and between the row and the outline, nm.
pub const ROW_GAP: i64 = 5_000_000;
/// The largest outline side a new board takes, nm (500 mm).
pub const MAX_OUTLINE: i64 = 500_000_000;

/// The copper stack of a new board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stack {
    /// Front and back copper.
    Two,
    /// Front, two inner layers and back.
    Four,
}

impl Stack {
    /// `2` or `4`, optionally followed by `layers`.
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim().trim_end_matches("layers").trim() {
            "2" => Ok(Self::Two),
            "4" => Ok(Self::Four),
            other => Err(format!(
                "a new board has 2 or 4 copper layers; {other:?} is neither"
            )),
        }
    }

    /// The copper layers from the front face down.
    pub fn copper(self) -> &'static [&'static str] {
        match self {
            Self::Two => &["F.Cu", "B.Cu"],
            Self::Four => &["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"],
        }
    }

    /// The cross-section from the front face down, each layer with its thickness in nm: 35 µm
    /// copper, and FR-4 between making 1.6 mm in all (a 1.53 mm core; or 0.2 mm prepreg, a
    /// 1.06 mm core and 0.2 mm prepreg).
    pub fn section(self) -> Vec<(&'static str, i64)> {
        match self {
            Self::Two => vec![("F.Cu", 35_000), ("core", 1_530_000), ("B.Cu", 35_000)],
            Self::Four => vec![
                ("F.Cu", 35_000),
                ("prepreg", 200_000),
                ("In1.Cu", 35_000),
                ("core", 1_060_000),
                ("In2.Cu", 35_000),
                ("prepreg", 200_000),
                ("B.Cu", 35_000),
            ],
        }
    }
}

/// What the builder selected for a new board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    pub stack: Stack,
    /// The rectangular outline's width and height, nm, its upper left corner at (0, 0).
    pub outline: Point,
    /// A footprint other than the one the symbol names, by reference: `Nickname:Name`.
    pub footprints: BTreeMap<String, String>,
}

impl BoardPlan {
    /// A plan from typed text: the stack, the outline in mm, and `REF=Nickname:Name` choices
    /// separated by commas (empty for none).
    pub fn parse(stack: &str, width: &str, height: &str, footprints: &str) -> Result<Self> {
        let outline = [
            mm_to_nm(width.trim().trim_end_matches("mm").trim(), "outline width")?,
            mm_to_nm(height.trim().trim_end_matches("mm").trim(), "outline height")?,
        ];
        if outline.iter().any(|v| *v <= 0 || *v > MAX_OUTLINE) {
            return Err(format!(
                "a board outline is wider and taller than zero and at most {} mm a side",
                nm_to_mm(MAX_OUTLINE)
            ));
        }
        let mut chosen = BTreeMap::new();
        for pair in footprints.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (reference, footprint) = pair
                .split_once('=')
                .map(|(r, f)| (r.trim(), f.trim()))
                .filter(|(r, f)| !r.is_empty() && f.contains(':'))
                .ok_or_else(|| {
                    format!("footprint choice {pair:?} is not written REF=Nickname:Name")
                })?;
            if chosen
                .insert(reference.to_owned(), footprint.to_owned())
                .is_some()
            {
                return Err(format!("{reference} is given two footprints"));
            }
        }
        Ok(Self {
            stack: Stack::parse(stack)?,
            outline,
            footprints: chosen,
        })
    }
}

/// The largest track a route takes, nm (5 mm), and the narrowest (0.1 mm).
pub const MAX_TRACK: i64 = 5_000_000;
/// The narrowest track a route takes, nm.
pub const MIN_TRACK: i64 = 100_000;
/// A route's through via: 0.6 mm across its land, 0.3 mm drill.
pub const VIA: [i64; 2] = [600_000, 300_000];

/// The pad of a board a builder names `REF.PAD`, with its placement.
pub fn board_pad<'a>(board: &'a BoardFile, label: &str) -> Result<(&'a Placement, &'a Pad)> {
    let (reference, number) = label
        .trim()
        .split_once('.')
        .ok_or_else(|| format!("{label:?} names no pad; write it REF.PAD, such as J1.2"))?;
    let placement = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some(reference))
        .ok_or_else(|| format!("the board has no part {reference}"))?;
    let pad = placement
        .footprint
        .pad(number)
        .ok_or_else(|| format!("{reference} has no pad {number}"))?;
    Ok((placement, pad))
}

/// One net to lay from a pad to a pad.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteRequest {
    pub net: String,
    /// `REF.PAD` it starts at.
    pub from: String,
    /// `REF.PAD` it ends at.
    pub to: String,
    /// The copper layer of the first track, and of the last.
    pub layers: (String, String),
    /// Where the route changes layer through a via; `None` keeps it on one layer.
    pub via: Option<Point>,
    /// Track width, nm.
    pub width: i64,
}

/// The KiCad change set that lays `route` on `board` (the project file `file`): one track, or a
/// track, a through via and a track. Refused, naming the object, when a pad is not on the net,
/// a track would lie on a layer its pad does not reach, a layer is not in the stack, the via
/// stands outside the outline or in a cutout, or the width is out of range.
pub fn route_net(
    board: &BoardFile,
    file: &str,
    route: &RouteRequest,
    ids: &mut Identities,
) -> Result<Vec<Edit>> {
    let copper = board.copper_layers();
    if !(MIN_TRACK..=MAX_TRACK).contains(&route.width) {
        return Err(format!(
            "a track is {} to {} mm wide",
            nm_to_mm(MIN_TRACK),
            nm_to_mm(MAX_TRACK)
        ));
    }
    for layer in [&route.layers.0, &route.layers.1] {
        if !copper.contains(layer) {
            return Err(format!(
                "{layer} is not a copper layer of this board; its stack is {}",
                copper.join(", ")
            ));
        }
    }
    let mut ends = Vec::new();
    for (label, layer) in [(&route.from, &route.layers.0), (&route.to, &route.layers.1)] {
        let (placement, pad) = board_pad(board, label)?;
        match placement.nets.get(&pad.number) {
            Some(net) if net == &route.net => {}
            Some(net) => {
                return Err(format!("{label} is on {net}, not on {}", route.net));
            }
            None => return Err(format!("{label} is on no net, so {} cannot reach it", route.net)),
        }
        let reaches = pad.copper_layers(&copper);
        if !reaches.contains(layer) {
            return Err(format!(
                "{label} has copper on {} only, so a track on {layer} cannot reach it{}",
                reaches.join(", "),
                if placement.mirror {
                    "; its part is flipped to the back"
                } else {
                    ""
                }
            ));
        }
        ends.push(placement.pad_at(pad));
    }
    let segment = |start: Point, end: Point, layer: &str, ids: &mut Identities| Edit {
        file: file.to_owned(),
        target: Target::Root,
        change: Change::AddSegment {
            start,
            end,
            width: route.width,
            layer: layer.to_owned(),
            net: Some(route.net.clone()),
            uuid: ids.next(),
        },
    };
    match route.via {
        None if route.layers.0 != route.layers.1 => Err(format!(
            "{} and {} are different layers; give the via where the route changes layer",
            route.layers.0, route.layers.1
        )),
        None => Ok(vec![segment(ends[0], ends[1], &route.layers.0, ids)]),
        Some(at) => {
            // The drawn outline, cutouts included: the via's land stays inside the board and
            // out of every cutout, at its centre and its four extreme points.
            let (outline, cutouts) = frame::outline(board)?;
            let r = VIA[0] / 2;
            let land = [
                at,
                [at[0] - r, at[1]],
                [at[0] + r, at[1]],
                [at[0], at[1] - r],
                [at[0], at[1] + r],
            ];
            if land
                .iter()
                .any(|p| !outline.contains(*p) || cutouts.iter().any(|c| c.contains(*p)))
            {
                return Err(format!(
                    "a via at ({}, {}) mm stands outside the board outline or in a cutout",
                    nm_to_mm(at[0]),
                    nm_to_mm(at[1])
                ));
            }
            let first = segment(ends[0], at, &route.layers.0, ids);
            let via = Edit {
                file: file.to_owned(),
                target: Target::Root,
                change: Change::AddVia {
                    at,
                    size: VIA[0],
                    drill: VIA[1],
                    layers: (
                        copper.first().cloned().unwrap_or_default(),
                        copper.last().cloned().unwrap_or_default(),
                    ),
                    net: Some(route.net.clone()),
                    uuid: ids.next(),
                },
            };
            let last = segment(at, ends[1], &route.layers.1, ids);
            Ok(vec![first, via, last])
        }
    }
}
