use std::collections::BTreeMap;

use crate::kicad::board::{BoardFile, Placement};
use crate::kicad::edit::{Change, Edit, Target};
use crate::kicad::footprint::Pad;
use crate::kicad::frame;
use crate::kicad::{Identities, mm_to_nm, nm_to_mm};
use crate::{Point, Result};

pub const ROW_GAP: i64 = 5_000_000;
pub const MAX_OUTLINE: i64 = 500_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stack {
    Two,
    Four,
}

impl Stack {
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim().trim_end_matches("layers").trim() {
            "2" => Ok(Self::Two),
            "4" => Ok(Self::Four),
            other => Err(format!(
                "a new board has 2 or 4 copper layers; {other:?} is neither"
            )),
        }
    }

    pub fn copper(self) -> &'static [&'static str] {
        match self {
            Self::Two => &["F.Cu", "B.Cu"],
            Self::Four => &["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"],
        }
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    pub stack: Stack,
    pub outline: Point,
    pub footprints: BTreeMap<String, String>,
}

impl BoardPlan {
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

pub const MAX_TRACK: i64 = 5_000_000;
pub const MIN_TRACK: i64 = 100_000;
pub const VIA: [i64; 2] = [600_000, 300_000];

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteRequest {
    pub net: String,
    pub from: String,
    pub to: String,
    pub layers: (String, String),
    pub via: Option<Point>,
    pub width: i64,
}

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
